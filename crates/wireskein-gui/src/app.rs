//! The app: a session of the GUI core and the frontend's own state (the theme, the panels' dock, windows, input in
//! progress). Every change of what is shown goes to the session as a command (`Ctx::run`); what the session gives
//! back for the frontend (`Outcome::Ui`, an export's text) is handled here. Background jobs run on two threads.

use crate::args::Args;
use crate::config::Config;
use crate::shell::Shell;
use crate::tabs::TabUi;
use crate::theme::{self, JpFont, Pal};
use eframe::egui::{self, RichText};
use egui_dock::tab_viewer::OnCloseResponse;
use egui_dock::{DockState, TabViewer};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, VecDeque};
use std::path::PathBuf;
use std::sync::mpsc::{Receiver, Sender, TryRecvError, channel};
use std::sync::{Arc, Mutex};
use std::time::Instant;
use wireskein_view::ahead::{self, Opened};
use wireskein_view::automation::AutoCmd;
use wireskein_view::capture::CaptureCmd;
use wireskein_view::command::{Command, UiAction, ViewId};
use wireskein_view::job::Job;
use wireskein_view::list::ListId;
use wireskein_view::session::{Answer, Delivery, Reason, Then};
use wireskein_view::text::tr;
use wireskein_view::{Lang, Outcome, Session};

// the parts of a frame the app times itself (the bench's breakdown, as the prototype's)
pub const P_WAVE: usize = 0;
pub const P_MINIMAP: usize = 1;
pub const P_LIST: usize = 2;
pub const P_MEASURE: usize = 3;
pub const P_OTHER_TABS: usize = 4;
pub const P_BARS: usize = 5;
pub const P_DOCK: usize = 6;
pub const P_APP: usize = 7;
/// the main thread's CPU time (meter.rs: Linux and Windows)
pub const P_CPU: usize = 8;
pub const P_N: usize = 9;

/// Frame times and the parts of a frame (the status line and the bench).
#[derive(Default)]
pub struct Perf {
    frames: VecDeque<(f64, f32)>,
    wave_ms: VecDeque<f32>,
    pub shapes: usize,
    pub acc: [f64; P_N],
    pub wave_vertices: usize,
    /// waveform panels drawn with the recording since it was opened
    pub drawn: u64,
}

impl Perf {
    pub fn frame(&mut self, now: f64, dt_ms: f32) {
        self.frames.push_back((now, dt_ms));
        while self.frames.front().is_some_and(|f| now - f.0 > 1.0) {
            self.frames.pop_front();
        }
    }
    pub fn wave(&mut self, ms: f32, shapes: usize) {
        self.wave_ms.push_back(ms);
        if self.wave_ms.len() > 120 {
            self.wave_ms.pop_front();
        }
        self.shapes = shapes;
    }
    pub fn fps(&self) -> (f32, f32) {
        let n = self.frames.len() as f32;
        (n, self.frames.iter().map(|f| f.1).sum::<f32>() / n.max(1.0))
    }
    pub fn wave_avg(&self) -> f32 {
        self.wave_ms.iter().sum::<f32>() / (self.wave_ms.len().max(1) as f32)
    }
}

/// How often the open file's stamp on its disk is looked at.
pub const DISK_POLL: std::time::Duration = std::time::Duration::from_secs(1);

/// A panel of the dock.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Tab {
    Wave(u32),
    List(u32),
    Measure,
    Markers,
    Channels,
    Buses,
    Search,
    Jobs,
    Recording,
    Run,
    Decode,
    Keys,
    Capture,
    Perf,
    Compare,
    /// the measurements table (`tools`)
    Stats,
    /// every period of a line (`tools`)
    Periods,
    /// the pattern search on the waveform (`tools`)
    Pattern,
    /// a terminal of the text read on a bus (`Session::terminals`)
    Terminal(u32),
    /// the analysis settings (definitions directories) and its export
    AnalysisSettings,
    /// the delay between two lines (`tools`)
    Delays,
    /// the spectrum of an analog line (`tools`)
    Spectrum,
    /// one analog line against another (`tools`)
    Xy,
    /// an analog line's periods over each other (`tools`)
    Persist,
    /// the rules of automated actions (`auto`)
    Auto,
    /// the results (`summary`: how it went, the verdict, the buses found, the reading's quality, the recording)
    Summary,
    /// what is chosen and what can be done with it (`detail`)
    Detail,
    /// the measuring tools, listed (`panels`)
    Tools,
    /// the definitions written in the app (`steer`)
    Drafts,
}

impl Tab {
    /// The panels one of which is enough (the others can be many).
    pub const SINGLE: [Tab; 26] = [
        Tab::Summary,
        Tab::Measure,
        Tab::Markers,
        Tab::Channels,
        Tab::Buses,
        Tab::Search,
        Tab::Jobs,
        Tab::Recording,
        Tab::Run,
        Tab::Decode,
        Tab::Keys,
        Tab::Capture,
        Tab::Perf,
        Tab::Compare,
        Tab::Stats,
        Tab::Periods,
        Tab::Pattern,
        Tab::AnalysisSettings,
        Tab::Delays,
        Tab::Spectrum,
        Tab::Xy,
        Tab::Persist,
        Tab::Auto,
        Tab::Detail,
        Tab::Tools,
        Tab::Drafts,
    ];
    pub fn text_key(&self) -> &'static str {
        match self {
            Tab::Wave(_) => "panel.wave",
            Tab::List(_) => "panel.list",
            Tab::Measure => "panel.measure",
            Tab::Markers => "panel.markers",
            Tab::Channels => "panel.channels",
            Tab::Buses => "panel.claims",
            Tab::Search => "side.find",
            Tab::Jobs => "panel.jobs",
            Tab::Recording => "panel.info",
            Tab::Run => "panel.run",
            Tab::Decode => "panel.decode",
            Tab::Keys => "panel.keys",
            Tab::Capture => "panel.capture",
            Tab::Perf => "panel.perf",
            Tab::Compare => "panel.compare",
            Tab::Stats => "panel.stats",
            Tab::Periods => "panel.periods",
            Tab::Pattern => "panel.pattern",
            Tab::Terminal(_) => "panel.terminal",
            Tab::AnalysisSettings => "panel.analysis_settings",
            Tab::Delays => "panel.delays",
            Tab::Spectrum => "panel.spectrum",
            Tab::Xy => "panel.xy",
            Tab::Persist => "panel.persist",
            Tab::Auto => "panel.auto",
            Tab::Summary => "side.results",
            Tab::Detail => "panel.detail",
            Tab::Tools => "side.measure",
            Tab::Drafts => "panel.drafts",
        }
    }

    /// Its name in the automation API (`GET /api/screenshot?panel=`), as the web app names its panels: the text
    /// key's last part ("persist", "claims", "info"), "analysis" for the analysis settings, a terminal with its id
    /// ("terminal-1"); None for a waveform view (the API's view) and a list (drawn with the views).
    pub fn api_name(&self) -> Option<String> {
        match self {
            Tab::Wave(_) | Tab::List(_) => None,
            Tab::Terminal(id) => Some(format!("terminal-{id}")),
            Tab::AnalysisSettings => Some("analysis".into()),
            Tab::Search => Some("search".into()),
            Tab::Summary => Some("summary".into()),
            Tab::Tools => Some("tools".into()),
            t => t.text_key().strip_prefix("panel.").map(str::to_string),
        }
    }

    /// The panel an API name names (`api_name`).
    pub fn from_api_name(name: &str) -> Option<Tab> {
        let name = name.trim();
        if let Some(id) = name.strip_prefix("terminal-") {
            return id.parse().ok().map(Tab::Terminal);
        }
        Tab::SINGLE.into_iter().find(|t| t.api_name().as_deref() == Some(name))
    }
}

/// A file the app asks where to save, or a recording to open.
#[derive(Clone, Debug, PartialEq)]
pub enum Prompt {
    Open {
        path: String,
    },
    /// files already chosen (in the system's dialog, a recent one pressed): opened as they are, nothing asked
    Files(Vec<String>),
    Save {
        what: SaveWhat,
        path: String,
    },
}

#[derive(Clone, Debug, PartialEq)]
pub enum SaveWhat {
    Text {
        text: String,
    },
    Range,
    /// a file per marker, into the folder given (`Command::ExportMarkerRanges`)
    MarkerFiles,
    Png {
        rgba: Arc<Vec<u8>>,
        w: u32,
        h: u32,
    },
    /// the recording a capture gave (in memory)
    Recording,
    /// what was said to the device in the last capture (`CaptureCmd::Report`)
    Report,
    /// a file the core made (`Outcome::File`)
    Bytes {
        bytes: Arc<Vec<u8>>,
    },
}

/// The frontend's state the panels share (none of it is the recording's or how it is looked at: that is the
/// session's).
pub struct Ui {
    pub pal: Pal,
    pub font: JpFont,
    pub status: Option<(String, bool, Instant)>,
    /// a command waiting for the key to bind to it
    pub binding: Option<String>,
    /// a screenshot asked for: the view's rect and where it goes (None: the save prompt)
    pub shot_wanted: Option<(egui::Rect, Option<PathBuf>)>,
    /// screenshots as the integration gives them back
    pub shots: Arc<Mutex<Vec<Arc<egui::ColorImage>>>>,
    pub perf: Perf,
    pub actions: Vec<UiAction>,
    pub recent: Vec<String>,
    /// the files being read before they are opened (`App::take_read`), and the reading stopped by the user
    pub reading: Option<String>,
    pub stop_reading: bool,
    /// a command that reads a long file waits until it is read (`Ctx::run`, `App::take_fetched`)
    pub reads_ahead: bool,
    /// the files being written (`App::writes`)
    pub writing: Option<String>,
    /// OS file dialogs (off in tests and the bench)
    pub dialogs: bool,
    pub bench_running: bool,
    /// the rules' sounds asked for (played by the system's player while there are OS dialogs: not in tests)
    pub sounds: u64,
    /// the rules' notices shown by the system's notifications (`Automation::system_notices`; the same: not in tests)
    pub system_notices: u64,
    /// what the analysis settings keep while typed
    pub settings: crate::steer::SettingsUi,
    /// the sigrok-cli tools file the capture panel edits (beside the config file; None: no config kept)
    pub sigrok_file: Option<PathBuf>,
    /// the arrangement fixed (`shell`): no panel is moved by a drag; off, the dock's
    pub fixed: bool,
    pub sizes: crate::shell::Sizes,
    /// the arrangements kept by a name (the settings': `Config::layouts`), for the menus that offer them
    pub kept_layouts: Vec<String>,
    /// the theme chosen, and the settings' page shown last
    pub theme: crate::prefs::Theme,
    pub settings_page: crate::prefs::Page,
    pub prefs: crate::prefs::PrefsUi,
    /// frame times and memory in the status line
    pub dev: bool,
    /// what the settings and menus ask of the app, done after the frame
    pub asks: Vec<crate::prefs::Ask>,
    /// something kept for the user changed in a panel
    pub keep: bool,
    /// the automation API's address while it is served, the config file, the graphics in use (shown in the settings)
    pub serving: Option<String>,
    pub config_at: Option<PathBuf>,
    pub gpu: String,
}

impl Ui {
    pub fn message(&mut self, text: impl Into<String>, error: bool) {
        self.status = Some((text.into(), error, Instant::now()));
    }

    /// An address opened in the browser (never by a test: it would be that of whoever runs it); said with the
    /// address when it could not be.
    pub fn browse(&mut self, url: &str) {
        if let Some(Err(e)) = self.dialogs.then(|| crate::browse::open(url)) {
            self.message(format!("{url} ({e})"), true);
        }
    }
}

/// What a panel works with: a tab's session and what the frontend keeps for it, and what it keeps for every tab.
/// Made for any tab, the one in front or a parked one (`App::tab_ctx`).
pub struct Ctx<'a> {
    pub s: &'a mut Session,
    pub u: &'a mut Ui,
    pub t: &'a mut TabUi,
}

impl Ctx<'_> {
    /// The same parts for a while (a dock's viewer keeps them).
    pub fn lend(&mut self) -> Ctx<'_> {
        Ctx {
            s: self.s,
            u: self.u,
            t: self.t,
        }
    }
    /// A command applied: its error said in the status line, its outcome handled. True when done (or when it waits for
    /// a long file it reads, which is read on a thread of its own first).
    pub fn run(&mut self, c: Command) -> bool {
        if self.u.reads_ahead
            && let Some((path, part)) = self.s.reads_long(&c)
        {
            self.t.to_read.push((c, path, part));
            return true;
        }
        self.run_now(c)
    }
    fn run_now(&mut self, c: Command) -> bool {
        let r = self.s.apply(c);
        self.outcome(r)
    }
    /// What a job made for the frontend (`Session::take_delivery`) handled as a command's outcome, a notice or an
    /// error in the status line.
    pub fn delivered(&mut self, d: Delivery) {
        self.delivered_from(d, None)
    }
    /// The same for a tab behind (`from`: its name; None: the one in front): what it says begins with its name, the
    /// system's notice has it in its title, a file to save waits in the tab's own prompt (said so), and an action of
    /// the frontend's, which would act on the tab in front, is left.
    pub fn delivered_from(&mut self, d: Delivery, from: Option<&str>) {
        let said = |m: String| match from {
            Some(f) => format!("{f}: {m}"),
            None => m,
        };
        match d {
            Delivery::Outcome(o) => match (from, o) {
                (None, o) => {
                    self.outcome(Ok(o));
                }
                (Some(_), Outcome::Ui(_) | Outcome::None) => {}
                (Some(_), o) => {
                    self.outcome(Ok(o));
                    let m = said(tr("tab.waits_behind", self.s.lang).to_string());
                    self.u.message(m, false);
                }
            },
            Delivery::Notice(k) => {
                let m = said(tr(k, self.s.lang).to_string());
                self.u.message(m, false);
            }
            Delivery::Note(t) => {
                if self.s.auto.system_notices {
                    self.u.system_notices += 1;
                    let title = match from {
                        Some(f) => format!("WireSkein — {f}"),
                        None => "WireSkein".to_string(),
                    };
                    if self.u.dialogs
                        && let Err(e) = crate::notify::show(&title, &t)
                    {
                        // the notice still shown, with why the system's was not
                        let m = said(format!("{t} ({}: {e})", tr("auto.no_system_notice", self.s.lang)));
                        self.u.message(m, true);
                        return;
                    }
                }
                self.u.message(said(t), false)
            }
            Delivery::Sound => {
                self.u.sounds += 1;
                if self.u.dialogs
                    && let Err(e) = crate::sound::play()
                {
                    let m = said(format!("{}: {e}", tr("auto.no_sound", self.s.lang)));
                    self.u.message(m, true);
                }
            }
            Delivery::Failed(e) => self.u.message(said(e), true),
        }
    }
    /// An outcome handled: an export or a file offered to save, an action of the frontend's, an error said in the
    /// status line. True when done.
    pub fn outcome(&mut self, r: Result<Outcome, String>) -> bool {
        match r {
            Ok(Outcome::None) => true,
            Ok(Outcome::Copy { text, said }) => {
                self.t.copy = Some(text);
                self.u.message(said, false);
                true
            }
            Ok(Outcome::Text { name, text, .. }) => {
                let path = free_path(default_dir().join(name));
                self.t.prompt = Some(Prompt::Save {
                    what: SaveWhat::Text { text },
                    path,
                });
                true
            }
            Ok(Outcome::File { name, bytes, .. }) => {
                let path = free_path(default_dir().join(name));
                self.t.prompt = Some(Prompt::Save {
                    what: SaveWhat::Bytes { bytes },
                    path,
                });
                true
            }
            Ok(Outcome::Ui(a)) => {
                self.u.actions.push(a);
                true
            }
            Err(e) => {
                self.u.message(e, true);
                false
            }
        }
    }
    /// A string of the core's catalogue in the session's language.
    pub fn t<'k>(&self, key: &'k str) -> &'k str {
        tr(key, self.s.lang)
    }
}

/// A screenshot of the window asked for; it comes back into `shots`.
pub fn request_shot(ctx: &egui::Context, shots: &Arc<Mutex<Vec<Arc<egui::ColorImage>>>>) {
    let shots = shots.clone();
    let c = ctx.clone();
    ctx.request_screenshot(move |img| {
        if let Ok(mut v) = shots.lock() {
            v.push(img);
        }
        c.request_repaint();
    });
}

/// Where files are offered to be saved first: the home directory, else the current one.
pub fn default_dir() -> PathBuf {
    let home = if cfg!(windows) { "USERPROFILE" } else { "HOME" };
    std::env::var_os(home)
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("."))
}

/// How often a frame is drawn while only jobs run (their progress shown; nothing moves): a 60 Hz screen's rate.
const JOBS_REPAINT: std::time::Duration = std::time::Duration::from_millis(16);

/// Jobs run on threads of their own; their results come back to the frame, to the tab they came from (tagged with
/// its key).
pub(crate) struct Workers {
    tx: Sender<(u64, Job)>,
    rx: Receiver<(u64, Job)>,
    out: usize,
    n: usize,
}

impl Workers {
    fn new(n: usize, ctx: Option<egui::Context>) -> Workers {
        let (tx, job_rx) = channel::<(u64, Job)>();
        let (done_tx, rx) = channel::<(u64, Job)>();
        let job_rx = Arc::new(Mutex::new(job_rx));
        for k in 0..n {
            let job_rx = job_rx.clone();
            let done_tx = done_tx.clone();
            let ctx = ctx.clone();
            let _ = std::thread::Builder::new()
                .name(format!("wireskein-job-{k}"))
                .spawn(move || {
                    loop {
                        let job = { job_rx.lock().map(|r| r.recv()) };
                        let Ok(Ok((key, mut job))) = job else { break };
                        job.run();
                        if done_tx.send((key, job)).is_err() {
                            break;
                        }
                        if let Some(c) = &ctx {
                            c.request_repaint();
                        }
                    }
                });
        }
        Workers { tx, rx, out: 0, n }
    }
    /// Jobs given back finished, each to its tab's session (a tab closed since: dropped); new ones handed out while
    /// a thread is free, the tab in front's first (`all[0]`).
    fn pump(&mut self, all: &mut [(u64, &mut Session)]) {
        while let Ok((key, j)) = self.rx.try_recv() {
            self.out -= 1;
            if let Some((_, s)) = all.iter_mut().find(|(k, _)| *k == key) {
                s.finish_job(j);
            }
        }
        for (key, s) in all.iter_mut() {
            while self.out < self.n {
                let Some(j) = s.take_job() else { break };
                if self.tx.send((*key, j)).is_ok() {
                    self.out += 1;
                }
            }
        }
    }
}

/// The times a recording took to open, to its first picture, its summaries and its analysis (the bench).
#[derive(Clone, Copy, Debug, Default)]
pub struct Opening {
    pub at: Option<Instant>,
    pub read_ms: f64,
    pub first_paint: Option<f64>,
    pub summaries_s: Option<f64>,
    pub analysis_s: Option<f64>,
}

/// The tabs as the API's events last told them: each tab's key and window, and the one in front.
pub(crate) type TabsSeen = (Vec<(u64, Option<u64>)>, u64);

pub struct App {
    pub s: Session,
    /// what the frontend keeps for every tab
    pub u: Ui,
    /// what it keeps for the tab in front (a parked tab holds its own: `tabs::Parked::ui`)
    pub t: TabUi,
    pub dock: DockState<Tab>,
    pub config: Config,
    config_path: Option<PathBuf>,
    pub(crate) config_dirty: bool,
    config_saved: Instant,
    workers: Option<Workers>,
    /// capture tasks on threads of their own (None: run in the frame, the tests)
    pub(crate) capture_threads: Option<crate::capture::CaptureThreads>,
    /// the tabs, in order: the one in front holds nothing (it is `s`, `dock`, `opening` and the per-tab parts of
    /// `u`), the others are parked (`tabs`)
    pub tabs: Vec<crate::tabs::TabSlot>,
    pub(crate) next_tab: u64,
    /// a tab's name being typed in the tab bar
    pub renaming: Option<crate::tabs::Renaming>,
    /// a tab being dragged along the tab bar (its index)
    pub(crate) tab_drag: Option<usize>,
    /// a tab being dragged along a window of tabs' bar (its key)
    pub(crate) window_drag: Option<u64>,
    /// the windows of tabs (`tabs::TabWindow`), and the key the next one gets
    pub windows: Vec<crate::tabs::TabWindow>,
    pub(crate) next_window: u64,
    /// the tab bars drawn this frame and the tabs dropped on them (put where they go once every window is drawn)
    pub(crate) bars: Vec<crate::tabs::BarSeen>,
    pub(crate) tab_drops: Vec<crate::tabs::TabDrop>,
    /// the bars as drawn the frame before, and where a tab being dragged was then (each bar marks where it would go)
    pub(crate) bars_last: Vec<crate::tabs::BarSeen>,
    pub(crate) drag_seen: Option<crate::tabs::TabDrop>,
    /// the automation API served (`remote`), and its commands waiting for their jobs
    pub remote: Option<crate::remote::Server>,
    pub(crate) remote_waits: Vec<crate::remote::Waiting>,
    /// a tab being closed (its question about what is unsaved waits)
    pub(crate) closing_tab: Option<u64>,
    /// the window closing: the tabs still to ask about what is unsaved
    pub(crate) quitting: Option<Vec<u64>>,
    pub(crate) quit_asked: Option<u64>,
    pub(crate) closing_app: bool,
    /// the demo device only (the tests): every tab's capture panel
    pub(crate) demo_devices: bool,
    pub opening: Opening,
    pub args: Args,
    pub bench: Option<crate::bench::Bench>,
    last_frame: Option<Instant>,
    last_cpu: Option<f64>,
    pub frames: u64,
    pub gpu: String,
    pub present: String,
    shot_done: bool,
    /// pictures of a view drawn away from the window (`shot`: the API's screenshot, Export PNG)
    pub(crate) offscreen: Option<crate::shot::Offscreen>,
    /// the main window's width as last drawn, in points
    pub(crate) window_w: f32,
    /// the window's pixels a point (the pictures drawn as the screen has them)
    pub ppp: f32,
    /// what each tab was last seen as, for the API's events (by the tab's key), and the tabs then
    pub(crate) watches: HashMap<u64, wireskein_view::events::Watch>,
    pub(crate) tabs_seen: Option<TabsSeen>,
    pub(crate) started: Instant,
    /// the tab drawn in its own window just now (what only the main window does is left)
    pub(crate) in_window: Option<u64>,
    /// how many times a tab behind was swapped into the front and back (`with_tab`, `switch_tab`; the tests see that
    /// a tab in a window of its own is drawn from its parts without)
    pub swaps: u64,
    /// what every tab shares as last made the same between a tab in a window of its own (its key) and the one in
    /// front (`App::sync_shared`)
    pub(crate) shared_synced: HashMap<u64, crate::tabs::Shared>,
    /// a recording asked to be opened from a tab's own window (opened by the main window)
    pub(crate) open_later: Vec<String>,
    /// long files read on a thread of their own before they are opened (None: read as they are opened; the tests,
    /// the bench and --shot, which time and wait for the opening itself)
    pub reader: Option<ahead::Reader>,
    /// what was read of the one being opened now, and when it was asked for (`take_read`)
    read: Option<(Instant, Vec<ahead::Ahead>)>,
    /// the files read for a command that waits for them, each with its tab's key
    fetches: Vec<(u64, ahead::Fetch)>,
    /// why some of those asked for together were not opened, until the last of them is read
    unread: Vec<String>,
    /// long recordings written on a thread of their own before they are saved: what asks for a frame once one is
    /// written (None: written as they are saved, as for `reader`), and those being written
    pub writer: Option<Arc<dyn Fn() + Send + Sync>>,
    pub(crate) writes: Vec<Write>,
    /// files a later start of the app or the OS asked to open (`single`): each opened in a tab, the app brought to
    /// the front
    pub inbox: Option<crate::single::Inbox>,
    /// what a tab's own window asked of the main one (put back, closed)
    pub tab_window_asks: Vec<(u64, crate::tabs::WindowAsk)>,
    title: String,
    /// the fonts and theme not yet put into the frame's context (headless)
    pending_init: bool,
}

/// An arrangement by name: "standard", "list" (the results list as large as the waveform), "two" (two waveforms, one
/// under the other): the sizes and the views it needs.
pub fn preset(kind: &str, s: &mut Session, sizes: &mut crate::shell::Sizes) {
    let list = crate::shell::Sizes::default().list;
    sizes.list = if kind == "list" { 0.55 } else { list };
    if kind == "two" && s.views.len() < 2 {
        let focus = s.focus;
        let _ = s.apply(Command::AddView);
        let _ = s.apply(Command::FocusView(focus));
    } else if kind != "two" {
        while s.views.len() > 1 {
            let id = s.views[s.views.len() - 1].id;
            if s.apply(Command::CloseView(id)).is_err() {
                break;
            }
        }
    }
}

/// The dock's waveform and list panels mapped onto the session's views and lists (a layout kept from another run
/// names ids this session has not: they are made, or the panel dropped).
pub(crate) fn adopt(dock: &mut DockState<Tab>, s: &mut Session) {
    let mut views: Vec<u32> = vec![];
    let mut lists: Vec<u32> = vec![];
    for (_, t) in dock.iter_all_tabs() {
        match t {
            Tab::Wave(v) => views.push(*v),
            Tab::List(l) => lists.push(*l),
            _ => {}
        }
    }
    let mut vmap = HashMap::new();
    for (k, v) in views.iter().enumerate() {
        let id = if k < s.views.len() {
            s.views[k].id.0
        } else {
            let focus = s.focus;
            let _ = s.apply(Command::AddView);
            let id = s.focus.0;
            let _ = s.apply(Command::FocusView(focus));
            id
        };
        vmap.insert(*v, id);
    }
    let mut lmap = HashMap::new();
    for (k, l) in lists.iter().enumerate() {
        let id = if k < s.lists.len() {
            s.lists[k].id.0
        } else {
            let _ = s.apply(Command::AddList);
            s.lists.last().map(|l| l.id.0).unwrap_or(1)
        };
        lmap.insert(*l, id);
    }
    // a terminal panel kept: a terminal of the session's (showing the first source there is)
    let mut tmap = HashMap::new();
    for (_, t) in dock.iter_all_tabs() {
        if let Tab::Terminal(x) = t
            && !tmap.contains_key(x)
        {
            let _ = s.apply(Command::AddTerminal { source: None });
            tmap.insert(*x, s.terminals.last().map(|t| t.id.0).unwrap_or(0));
        }
    }
    for (_, t) in dock.iter_all_tabs_mut() {
        match t {
            Tab::Wave(v) => *v = vmap[v],
            Tab::List(l) => *l = lmap[l],
            Tab::Terminal(x) => *x = tmap[x],
            _ => {}
        }
    }
}

impl App {
    /// The app without a window (tests): fonts carried, no OS dialogs, jobs stepped in the frame.
    /// Its fonts and theme go into the context of its first frame.
    pub fn headless(args: Args) -> App {
        let ctx = egui::Context::default();
        let mut a = App::with(&ctx, args, JpFont::Carried, false, None);
        // the demo device only: a test never lists or opens a real probe
        a.s.set_capture_registry(wireskein_capture::Registry::new().with(Box::new(wireskein_capture::demo::Demo)));
        a.demo_devices = true;
        a.u.dialogs = false;
        a.pending_init = true;
        a
    }

    /// The app in its window (`cc` from eframe).
    pub fn new(cc: &eframe::CreationContext, args: Args) -> App {
        let font = theme::install_fonts(&cc.egui_ctx, true);
        let path = if args.no_config { None } else { crate::config::path() };
        let mut a = App::with(&cc.egui_ctx, args, font, true, path);
        a.s.set_capture_registry(wireskein_sources::builtin());
        if let Some(rs) = &cc.wgpu_render_state {
            let i = rs.adapter.get_info();
            a.gpu = format!(
                "{} ({:?}, {:?}, driver {} {}), target {:?}",
                i.name, i.backend, i.device_type, i.driver, i.driver_info, rs.target_format
            );
            a.present = crate::bench::present_info(cc, rs, &a.args);
            a.u.gpu = a.gpu.clone();
        }
        a
    }

    /// The languages the system asks for, most wanted first (the user's settings on Windows and macOS, the
    /// locale's variables elsewhere).
    fn wanted_languages() -> Vec<String> {
        sys_locale::get_locales().collect()
    }

    fn with(ctx: &egui::Context, args: Args, font: JpFont, threads: bool, config_path: Option<PathBuf>) -> App {
        let (mut config, unread) = config_path.as_deref().map(Config::start_with).unwrap_or_default();
        let mut s = Session::new();
        let lang = args
            .lang
            .as_deref()
            .map(Lang::of_locale)
            .or(config.lang)
            .unwrap_or_else(|| Lang::of_locales(&Self::wanted_languages()));
        let _ = s.apply(Command::SetLang(lang));
        // a recording kept nowhere else (a capture in memory, markers not written back) is asked about before it goes
        s.ask_unsaved = true;
        // a capture started while a recording is open goes in a tab of its own (`UiAction::CaptureInTab`)
        s.capture_in_tab = true;
        if let Some(k) = &config.keymap {
            let _ = s.apply(Command::SetKeymap(k.clone()));
        }
        let _ = s.apply(Command::SetSnap(config.snap));
        let _ = s.apply(Command::SetAutoReload(config.auto_reload));
        // the definitions directories the user chose, else the environment's (as the command line takes them)
        let defs: Vec<String> = if !config.definitions.is_empty() {
            config.definitions.clone()
        } else {
            std::env::var_os("WIRESKEIN_DEFINITIONS")
                .map(|v| {
                    std::env::split_paths(&v)
                        .filter(|p| !p.as_os_str().is_empty())
                        .map(|p| p.to_string_lossy().to_string())
                        .collect()
                })
                .unwrap_or_default()
        };
        if !defs.is_empty() {
            let _ = s.apply(Command::SetDefinitions(defs));
        }
        // the definitions written here (one refused, as a file of another version may be: none kept, said so)
        if !config.drafts.is_empty()
            && let Err(e) = s.apply(Command::SetDrafts(config.drafts.clone()))
        {
            s.last_error = Some(e);
        }
        if let Some(p) = unread {
            s.last_error = Some(tr("ui.config_unread", lang).replace("{path}", &p.to_string_lossy()));
        }
        s.capture.owner = format!("wireskein-gui {}", env!("CARGO_PKG_VERSION"));
        let _ = s.apply(Command::Capture(CaptureCmd::SetPresets(config.capture_presets.clone())));
        let _ = s.apply(Command::Capture(CaptureCmd::SetKnown(config.capture_known.clone())));
        // a rule may run a program here (the desktop app's own: written in its panel, or kept in its settings)
        s.auto.programs = true;
        let _ = s.apply(Command::Auto(AutoCmd::SetRules(config.auto_rules.clone())));
        let _ = s.apply(Command::Auto(AutoCmd::SystemNotices(config.system_notices)));
        if let Some(f) = &config.capture_form {
            let _ = s.apply(Command::Capture(CaptureCmd::Set(f.clone().of_last_run())));
            // the device of last time opened for the form once a listing finds it connected
            s.capture.open_last = true;
        }
        let theme = match (args.dark, config.theme) {
            (Some(d), _) => dark_theme(d),
            (None, Some(t)) => t,
            (None, None) => dark_theme(config.dark.unwrap_or(true)),
        };
        let dark = theme != crate::prefs::Theme::Light;
        ctx.set_theme(theme_preference(theme));
        config.arrangement_carried(s.lang);
        let mut sizes = config.sizes;
        let mut fixed = config.fixed.unwrap_or(true);
        // (the ribbon's tab is not carried over a start: it begins on "Capture")
        let kept_shell = |k: &crate::config::ShellKept, s: &mut Session| {
            let sh = k.put(&mut s.screen);
            s.screen.tab = Default::default();
            sh
        };
        let mut shell = config.shell.clone().map(|k| kept_shell(&k, &mut s)).unwrap_or_default();
        let mut dock = None;
        match args.layout.as_deref() {
            Some(n) if config.layouts.contains_key(n) => match kept_arrangement(&config.layouts[n]) {
                Some(Kept::Dock(d)) => (dock, fixed) = (Some(*d), false),
                Some(Kept::Fixed(k, z)) => (shell, sizes, fixed) = (k.put(&mut s.screen), z, true),
                None => {}
            },
            Some(n) => preset(n, &mut s, &mut sizes),
            None if !fixed => {
                dock = config
                    .dock
                    .clone()
                    .and_then(|v| serde_json::from_value::<DockState<Tab>>(v).ok());
            }
            None => {}
        }
        let mut dock = dock.unwrap_or_else(|| crate::shell::to_dock(&s, &shell, &sizes, args.size.0));
        adopt(&mut dock, &mut s);
        let bench = args.bench.clone().map(crate::bench::Bench::new);
        let writer = (threads && bench.is_none() && args.shot.is_none()).then(|| {
            let ctx = ctx.clone();
            Arc::new(move || ctx.request_repaint()) as Arc<dyn Fn() + Send + Sync>
        });
        let reader = writer.clone().map(ahead::Reader::new);
        let u = Ui {
            pal: theme::pal(dark),
            font,
            status: None,
            binding: None,
            shot_wanted: None,
            shots: Default::default(),
            perf: Perf::default(),
            actions: vec![],
            recent: config.recent.clone(),
            reading: None,
            stop_reading: false,
            reads_ahead: false,
            writing: None,
            dialogs: true,
            settings: Default::default(),
            bench_running: bench.is_some(),
            sounds: 0,
            system_notices: 0,
            sigrok_file: config_path
                .as_ref()
                .and_then(|p| p.parent().map(|d| d.join(wireskein_sources::sigrok::FILE))),
            fixed,
            sizes,
            kept_layouts: vec![],
            theme,
            settings_page: Default::default(),
            prefs: Default::default(),
            dev: config.dev,
            asks: vec![],
            keep: false,
            serving: None,
            config_at: config_path.clone(),
            gpu: String::new(),
        };
        let mut app = App {
            s,
            u,
            t: TabUi {
                shell,
                ..Default::default()
            },
            dock,
            config,
            config_path,
            config_dirty: false,
            config_saved: Instant::now(),
            workers: threads.then(|| Workers::new(2, Some(ctx.clone()))),
            capture_threads: threads.then(|| crate::capture::CaptureThreads::new(Some(ctx.clone()))),
            tabs: vec![crate::tabs::TabSlot {
                key: 1,
                parked: None,
                name: None,
                window: None,
            }],
            renaming: None,
            tab_drag: None,
            window_drag: None,
            windows: vec![],
            next_window: 1,
            bars: vec![],
            tab_drops: vec![],
            bars_last: vec![],
            drag_seen: None,
            remote: None,
            remote_waits: vec![],
            next_tab: 2,
            closing_tab: None,
            quitting: None,
            quit_asked: None,
            closing_app: false,
            demo_devices: false,
            opening: Opening::default(),
            args,
            bench,
            last_frame: None,
            last_cpu: None,
            frames: 0,
            gpu: String::new(),
            present: String::new(),
            shot_done: false,
            offscreen: None,
            window_w: 1366.0,
            ppp: 1.0,
            watches: HashMap::new(),
            tabs_seen: None,
            started: Instant::now(),
            in_window: None,
            swaps: 0,
            shared_synced: HashMap::new(),
            open_later: vec![],
            reader,
            read: None,
            fetches: vec![],
            unread: vec![],
            writer,
            writes: vec![],
            inbox: None,
            tab_window_asks: vec![],
            title: String::new(),
            pending_init: false,
        };
        // the automation API, when asked for (the command line, or kept on in the config)
        if app.args.listen || app.config.listen {
            app.set_remote(ctx, true);
        }
        if let Some(n) = app.args.synth {
            let lines = app.args.lines;
            app.open_with(Command::OpenSynth { changes: n, lines }, None);
        } else if let Some(p) = app.args.file.clone() {
            // (the others given too, each in a tab of its own)
            let more = app.args.more_files.clone();
            let all: Vec<String> = std::iter::once(p)
                .chain(more)
                .map(|p| p.to_string_lossy().into())
                .collect();
            app.open_paths(&all);
        }
        app
    }

    /// The files a later start or the OS asked to open (`single::Inbox`): each in a tab of its own, the part asked;
    /// the app brought to the front (asked even with none: a start with no file shows the app open).
    pub fn take_inbox(&mut self, ctx: &egui::Context) {
        let Some(asks) = self.inbox.as_ref().map(|i| i.take()) else {
            return;
        };
        if asks.is_empty() {
            return;
        }
        for a in asks {
            let keep = self.args.part;
            self.args.part = a.part;
            self.open_paths(&a.paths);
            self.args.part = keep;
        }
        ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(false));
        ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
    }

    /// Paths opened one after another, each in a tab of its own (`open_path`; a folder that is no test run: the
    /// recordings in it). Those that did not open are said together at the end: one that opens after them, in the
    /// tab they left empty, would hide why.
    pub fn open_paths(&mut self, paths: &[String]) {
        let mut why: Vec<String> = vec![];
        let mut files = vec![];
        for p in paths {
            match recordings_in(p, self.s.lang) {
                Ok(f) => files.extend(f),
                Err(e) => why.push(e),
            }
        }
        // long ones are read on a thread of their own, the window drawn meanwhile (`take_read` opens them)
        if let Some(r) = self.reader.as_mut()
            && ahead::bytes_of(&files) >= ahead::LONG
        {
            self.unread.extend(why);
            r.ask(files, self.args.part);
            return;
        }
        for f in ahead::joined(files) {
            why.extend(self.open_one(f));
        }
        self.say_unopened(why);
    }

    /// One of the files asked for opened; why it was not.
    fn open_one(&mut self, what: Opened) -> Option<String> {
        match what {
            Opened::Path(p) => self.open_path(&p),
            Opened::Set(all) => self.open_set(&all),
            // (what a shot's files make is no file: it has no place to be saved back to)
            Opened::Made { name, text } => {
                let bytes = text.into_bytes();
                self.open_with(Command::OpenBytes { name, bytes, part: 0 }, None);
            }
        }
        self.t.not_opened.take()
    }

    /// The files read ahead opened as they come, each in a tab of its own; the ones that could not be said at the end.
    fn take_read(&mut self) {
        if std::mem::take(&mut self.u.stop_reading)
            && let Some(r) = self.reader.as_mut()
        {
            r.stop();
            self.fetches.clear();
            let why = std::mem::take(&mut self.unread);
            self.say_unopened(why);
        }
        while let Some(got) = self.reader.as_mut().and_then(|r| r.pump()) {
            match got {
                ahead::Got::Read {
                    what,
                    read,
                    part,
                    since,
                } => {
                    let keep = std::mem::replace(&mut self.args.part, part);
                    self.read = Some((since, read));
                    let why = self.open_one(what);
                    self.unread.extend(why);
                    self.read = None;
                    self.s.read_ahead(vec![]);
                    self.args.part = keep;
                }
                ahead::Got::End => {
                    let why = std::mem::take(&mut self.unread);
                    self.say_unopened(why);
                }
            }
        }
        self.take_fetched();
        let name = |p: &std::path::Path| {
            let n = p.file_name().unwrap_or(p.as_os_str());
            n.to_string_lossy().to_string()
        };
        self.u.reading = self.reader.as_ref().and_then(|r| r.reading()).map(|files| {
            let names: Vec<String> = (files.iter().take(3)).map(|f| name(std::path::Path::new(f))).collect();
            let more = if files.len() > names.len() { ", …" } else { "" };
            names.join(", ") + more
        });
        if self.u.reading.is_none() {
            self.u.reading = self.fetches.first().map(|(_, f)| name(&f.path));
        }
    }

    /// The commands that wait for a long file (`Ctx::run`, any tab's) done once it is read.
    fn take_fetched(&mut self) {
        self.u.reads_ahead = self.reader.is_some();
        for i in 0..self.tabs.len() {
            let key = self.tabs[i].key;
            let Some((cx, _)) = self.tab_parts(i) else { continue };
            for (cmd, path, part) in std::mem::take(&mut cx.t.to_read) {
                // (asked for again while it is read)
                if self.fetches.iter().any(|(k, f)| *k == key && f.cmd == cmd) {
                    continue;
                }
                let wake = self.writer.clone().unwrap_or_else(|| Arc::new(|| {}));
                match ahead::Fetch::start(cmd.clone(), path, part, wake) {
                    Some(f) => self.fetches.push((key, f)),
                    None => {
                        if let Some((mut cx, _)) = self.tab_parts(i) {
                            cx.run_now(cmd);
                        }
                    }
                }
            }
        }
        let mut k = 0;
        while k < self.fetches.len() {
            let Some(read) = self.fetches[k].1.pump() else {
                k += 1;
                continue;
            };
            let (key, f) = self.fetches.remove(k);
            // (its tab closed meanwhile, or another recording opened in it: let go)
            let Some(i) = self.tabs.iter().position(|t| t.key == key) else {
                continue;
            };
            let Some((mut cx, _)) = self.tab_parts(i) else { continue };
            let open = cx.s.doc.as_ref().is_some_and(|d| match &d.source {
                wireskein_view::document::Source::Path(p) => *p == f.path,
                _ => false,
            });
            if f.cmd == Command::Reload && !open {
                continue;
            }
            cx.s.read_ahead(read);
            cx.run_now(f.cmd);
            cx.s.read_ahead(vec![]);
            cx.t.disk_checked = None;
        }
    }

    /// Those of the files asked for that did not open, all said together.
    fn say_unopened(&mut self, why: Vec<String>) {
        if why.is_empty() {
            return;
        }
        self.u.message(why.join("  "), true);
        if self.s.doc.is_none() && self.s.run.is_none() {
            self.t.not_opened = Some(why.join("\n"));
        }
    }

    /// Recordings captured together, in one tab: the others of them under the first (`Command::OpenBeside`).
    fn open_set(&mut self, all: &[String]) {
        let Some((first, others)) = all.split_first() else {
            return;
        };
        self.open_path(first);
        if self.t.not_opened.is_some() || self.s.confirm().is_some() {
            return;
        }
        let mut why = vec![];
        for p in others {
            if let Err(e) = self.s.apply(Command::OpenBeside { path: p.clone() }) {
                why.push(e);
            }
        }
        if !why.is_empty() {
            self.t.not_opened = Some(why.join("\n"));
        }
    }

    /// A path opened: a run (a directory, or its run.json) or a recording.
    pub fn open_path(&mut self, p: &str) {
        let cmd = if ahead::is_run(std::path::Path::new(p)) {
            Command::OpenRun {
                path: p.into(),
                capture: None,
            }
        } else {
            Command::OpenPath {
                path: p.into(),
                part: self.args.part,
            }
        };
        self.open_with(cmd, Some(p.to_string()));
    }

    pub(crate) fn open_with(&mut self, cmd: Command, path: Option<String>) {
        // a recording opened goes in a tab of its own (the one in front when it is empty)
        if self.s.doc.is_some() || self.s.run.is_some() || self.s.capture.busy() {
            self.new_tab();
        }
        self.keep_channels();
        self.t.not_opened = None;
        // (one read ahead: since it was asked for)
        let (t, read) = self.read.take().unwrap_or((Instant::now(), vec![]));
        self.s.read_ahead(read);
        let ok = Ctx {
            s: &mut self.s,
            u: &mut self.u,
            t: &mut self.t,
        }
        .run(cmd);
        if !ok {
            // (kept on the tab's start screen as well: the status line's goes by itself)
            self.t.not_opened = self.s.last_error.clone();
            return;
        }
        if self.s.confirm().is_some() {
            // the recording open is not saved: opened once the question is answered
            self.t.after_confirm = path;
            return;
        }
        self.opened(t, path);
    }

    /// A recording just opened (since `t`): drawn afresh, the path kept in the recent ones, its channels as last
    /// time.
    fn opened(&mut self, t: Instant, path: Option<String>) {
        self.opened_at(self.active_tab(), t, path)
    }

    /// A recording's file opened, or one saved here: the first of the recent ones.
    pub(crate) fn lately(&mut self, path: &str) {
        self.config.opened(path);
        self.u.recent = self.config.recent.clone();
        self.config_dirty = true;
    }

    /// A recording opened in tab i (the one in front, or one in a window of its own, from its own parts): drawn
    /// afresh, its file among the recent ones, its layout and its tab's name as kept for it.
    pub(crate) fn opened_at(&mut self, i: usize, t: Instant, path: Option<String>) {
        if let Some(p) = &path {
            self.lately(p);
        }
        self.u.perf.drawn = 0;
        let Some(slot) = self.tabs.get_mut(i) else { return };
        let (s, tu, opening) = match slot.parked.as_mut() {
            None => (&mut self.s, &mut self.t, &mut self.opening),
            Some(p) => {
                let p = &mut **p;
                (&mut p.s, &mut p.ui, &mut p.opening)
            }
        };
        *opening = Opening {
            at: Some(t),
            read_ms: t.elapsed().as_secs_f64() * 1e3,
            ..Default::default()
        };
        tu.waves.clear();
        if path.is_some() {
            let file = recording_path_of(s);
            // the layout kept in the file first (the core opened it so); the one in the settings when it has none
            if !s.layout_from_file()
                && let Some(file) = &file
                && let Some(l) = self.config.channels_of(file)
                && let Ok(l) = serde_json::from_value(l.clone())
            {
                let _ = s.apply(Command::SetLayout(l));
            }
            // the name its tab was given last time
            slot.name = file.and_then(|f| self.config.tab_name_of(&f).map(str::to_string));
        }
        let _ = s.apply(Command::Fit);
    }

    /// A capture's recording opened by the session: drawn afresh, as a recording opened by hand.
    fn captured(&mut self) {
        self.opening = Opening {
            at: Some(Instant::now()),
            ..Default::default()
        };
        self.u.perf.drawn = 0;
        self.t.waves.clear();
        let _ = self.s.apply(Command::Fit);
    }

    /// A capture started while a recording is open (in tab i): taken in a new tab after the one in front, the
    /// recording open stays as it is.
    pub(crate) fn capture_in_new_tab(&mut self, i: usize) {
        let h = self.tab_parts(i).and_then(|(cx, _)| cx.s.take_capture_handoff());
        if let Some(h) = h {
            self.new_tab();
            if let Err(e) = self.s.apply(Command::Capture(CaptureCmd::StartFrom(Box::new(h)))) {
                self.u.message(e, true);
            }
        }
    }

    /// The rules of automated actions kept for the user (when they changed in the tab in front: added, turned on or
    /// off, off by their times).
    fn keep_rules(&mut self) {
        if self.config.auto_rules != self.s.auto.rules {
            self.config.auto_rules = self.s.auto.rules.clone();
            self.config_dirty = true;
        }
        if self.config.system_notices != self.s.auto.system_notices {
            self.config.system_notices = self.s.auto.system_notices;
            self.config_dirty = true;
        }
    }

    /// The capture panel's presets and form kept for the user (when they changed).
    fn keep_capture(&mut self) {
        let m = &self.s.capture;
        if self.config.capture_presets != m.presets {
            self.config.capture_presets = m.presets.clone();
            self.config_dirty = true;
        }
        if self.config.capture_known != m.known {
            self.config.capture_known = m.known.clone();
            self.config_dirty = true;
        }
        if !m.settings.source.is_empty() && self.config.capture_form.as_ref() != Some(&m.settings) {
            self.config.capture_form = Some(m.settings.clone());
            self.config_dirty = true;
        }
    }

    /// The recording's path on a disk, if it has one.
    fn recording_path(&self) -> Option<String> {
        recording_path_of(&self.s)
    }

    /// The channel layout of the recording open kept for the next time it is opened.
    pub(crate) fn keep_channels(&mut self) {
        if let Some(p) = self.recording_path()
            && let Ok(v) = serde_json::to_value(&self.s.layout)
        {
            self.config.keep_channels(&p, v);
            self.config_dirty = true;
        }
    }

    fn save_config(&mut self) {
        let Some(p) = self.config_path.clone() else { return };
        self.config.lang = Some(self.s.lang);
        self.config.dark = Some(self.u.pal.dark);
        self.config.theme = Some(self.u.theme);
        self.config.dev = self.u.dev;
        self.config.fixed = Some(self.u.fixed);
        self.config.sizes = self.u.sizes;
        self.config.shell = Some(crate::config::ShellKept::of(&self.t.shell, &self.s.screen));
        self.config.keymap = Some(self.s.keymap.clone());
        self.config.snap = self.s.snap;
        self.config.auto_reload = self.s.auto_reload;
        // (the dock is the user's only while the arrangement is not fixed)
        self.config.dock = if self.u.fixed {
            None
        } else {
            serde_json::to_value(&self.dock).ok()
        };
        if let Err(e) = self.config.save_to(&p) {
            self.u.message(format!("{}: {e}", p.display()), true);
        }
        self.config_dirty = false;
        self.config_saved = Instant::now();
    }

    pub fn ctx(&mut self) -> Ctx<'_> {
        Ctx {
            s: &mut self.s,
            u: &mut self.u,
            t: &mut self.t,
        }
    }

    /// Keys (`keys`) of the tab in front.
    pub(crate) fn keys(&mut self, ui: &egui::Ui) {
        if keys(ui, &mut self.ctx()) {
            self.config_dirty = true;
        }
    }

    /// What the session handed back for the frontend, for the tab in front.
    pub(crate) fn actions(&mut self, ctx: &egui::Context) {
        let i = self.active_tab();
        for a in std::mem::take(&mut self.u.actions) {
            self.action_at(i, self.in_window, a, ctx);
        }
    }

    /// A frontend's action for tab i (`window`: the window of its own it is drawn in, None: the main window's tab
    /// in front) done from its own parts, a picture of its view too (`export_png_at`): never brought to the front.
    pub fn action_at(&mut self, i: usize, window: Option<u64>, a: UiAction, ctx: &egui::Context) {
        // in a tab's own window: what changes the tabs or the main window's lists is the main window's
        if let Some(key) = window {
            match a {
                UiAction::NewTab | UiAction::NextTab | UiAction::PrevTab | UiAction::DetachList => return,
                UiAction::CaptureInTab => {
                    self.tab_window_asks.push((key, crate::tabs::WindowAsk::Capture));
                    return;
                }
                UiAction::CloseTab => {
                    self.tab_window_asks.push((key, crate::tabs::WindowAsk::Close));
                    return;
                }
                UiAction::DetachTab => {
                    self.tab_window_asks.push((key, crate::tabs::WindowAsk::Back));
                    return;
                }
                _ => {}
            }
        }
        match a {
            UiAction::ToggleTheme => {
                self.set_theme(ctx, dark_theme(!self.u.pal.dark));
                return;
            }
            UiAction::RenameTab => {
                self.begin_rename(i);
                return;
            }
            UiAction::NewTab => {
                self.new_tab();
                return;
            }
            UiAction::CaptureInTab => {
                self.capture_in_new_tab(i);
                return;
            }
            UiAction::CloseTab => {
                self.close_tab(i);
                return;
            }
            UiAction::DetachTab => {
                self.detach_tab(i);
                return;
            }
            UiAction::NextTab => {
                self.step_tab(true);
                return;
            }
            UiAction::PrevTab => {
                self.step_tab(false);
                return;
            }
            UiAction::ExportPng => {
                self.export_png_at(i);
                return;
            }
            UiAction::OpenRangeTab => {
                // the range as a recording of its own (taken from the tab that asked), in a new tab after the one
                // in front: the tab it came from stays as it is
                let doc = self.tab_parts(i).and_then(|(cx, _)| cx.s.take_tab());
                match doc {
                    Some(Ok(doc)) => {
                        self.new_tab();
                        self.s.open(doc);
                    }
                    Some(Err(e)) => self.u.message(e, true),
                    None => {}
                }
                return;
            }
            _ => {}
        }
        let Some((mut cx, dock)) = self.tab_parts(i) else {
            return;
        };
        let cx = &mut cx;
        match a {
            UiAction::OpenPalette => cx.t.palette = Some((String::new(), 0)),
            UiAction::Settings => {
                let page = cx.u.settings_page;
                cx.t.shell.settings = match cx.t.shell.settings {
                    Some(_) => None,
                    None => Some(page),
                };
            }
            UiAction::ShowKeys => show_in(cx, dock, Tab::Keys),
            UiAction::OpenFile | UiAction::OpenRun => {
                let path = cx.u.recent.first().cloned().unwrap_or_default();
                cx.t.prompt = Some(Prompt::Open { path });
            }
            UiAction::FocusSearch => {
                cx.t.focus_search = true;
                show_in(cx, dock, Tab::Search);
            }
            UiAction::DetachList => {
                if let Some(l) = cx.s.lists.first().map(|l| l.id.0) {
                    cx.t.detach.push(l);
                }
            }
            UiAction::AddAnalysis => show_in(cx, dock, Tab::Decode),
            UiAction::AddTerminal => crate::steer::add_terminal(cx, None),
            UiAction::AnalysisSettings => cx.t.shell.settings = Some(crate::prefs::Page::Analysis),
            UiAction::Capture => show_in(cx, dock, Tab::Capture),
            UiAction::ShowSummary => show_in(cx, dock, Tab::Summary),
            UiAction::SaveRecording => cx.t.prompt = Some(save_recording_prompt(cx.s)),
            UiAction::OpenReference => show_in(cx, dock, Tab::Compare),
            UiAction::ExportRange => match cx.s.selection {
                Some(_) => {
                    let name =
                        cx.s.doc
                            .as_ref()
                            .map(|d| d.title.trim_end_matches(".wireskein").to_string())
                            .unwrap_or_default();
                    cx.t.prompt = Some(Prompt::Save {
                        what: SaveWhat::Range,
                        path: free_path(default_dir().join(format!("{name}-range.wireskein"))),
                    });
                }
                None => {
                    let m = tr("msg.no_range", cx.s.lang).to_string();
                    cx.u.message(m, true);
                }
            },
            UiAction::ExportByMarkers => {
                if cx.s.marker_files().is_empty() {
                    let m = tr("msg.no_marker_ranges", cx.s.lang).to_string();
                    cx.u.message(m, true);
                } else {
                    cx.t.prompt = Some(Prompt::Save {
                        what: SaveWhat::MarkerFiles,
                        path: default_dir().to_string_lossy().into(),
                    });
                }
            }
            UiAction::FocusViewTime => cx.t.tools.focus_span = true,
            UiAction::ShowStats => show_in(cx, dock, Tab::Stats),
            UiAction::ShowPeriods => show_in(cx, dock, Tab::Periods),
            UiAction::ShowPattern => show_in(cx, dock, Tab::Pattern),
            UiAction::ShowDelays => show_in(cx, dock, Tab::Delays),
            UiAction::ShowSpectrum => show_in(cx, dock, Tab::Spectrum),
            UiAction::ShowXy => show_in(cx, dock, Tab::Xy),
            UiAction::ShowPersist => show_in(cx, dock, Tab::Persist),
            UiAction::ShowAuto => show_in(cx, dock, Tab::Auto),
            // (done above)
            UiAction::ToggleTheme
            | UiAction::RenameTab
            | UiAction::NewTab
            | UiAction::CloseTab
            | UiAction::DetachTab
            | UiAction::NextTab
            | UiAction::PrevTab
            | UiAction::OpenRangeTab
            | UiAction::CaptureInTab
            | UiAction::ExportPng => {}
        }
    }

    /// Save the view as PNG for tab i, from its parts (in front or not): its view drawn on its own as the screen
    /// shows it (`view_image_at`), then the tab's own save prompt.
    fn export_png_at(&mut self, i: usize) {
        let Some((cx, _)) = self.tab_parts(i) else { return };
        let v = cx.t.png_view.take().unwrap_or(cx.s.focus.0);
        let name = cx.s.doc.as_ref().map(|d| d.title.clone()).unwrap_or("view".into());
        let ask = crate::shot::ViewShot {
            view: Some(v),
            ..Default::default()
        };
        let got = self.view_image_at(i, &ask);
        let Some((cx, _)) = self.tab_parts(i) else { return };
        match got {
            Ok((px, w, h)) => {
                cx.t.prompt = Some(Prompt::Save {
                    what: SaveWhat::Png {
                        rgba: Arc::new(px),
                        w,
                        h,
                    },
                    path: free_path(default_dir().join(format!("{name}.png"))),
                });
            }
            Err(e) => cx.u.message(e, true),
        }
    }

    /// A panel brought forward (added beside the first waveform if it is not in the dock).
    pub fn show_tab(&mut self, t: Tab) {
        let mut cx = Ctx {
            s: &mut self.s,
            u: &mut self.u,
            t: &mut self.t,
        };
        show_in(&mut cx, &mut self.dock, t)
    }

    /// Whether a panel is one that is seen in the main window (`shell::shown`).
    pub fn shows(&self, t: &Tab) -> bool {
        crate::shell::shown(&self.s, &self.t.shell, self.u.fixed, &self.dock, t)
    }

    /// The arrangement fixed again, or the dock's: begun as the screen is, so nothing jumps; the dock left kept by
    /// a name of its own to come back to.
    pub fn set_fixed(&mut self, on: bool) {
        if on == self.u.fixed {
            return;
        }
        if on {
            if let Ok(v) = serde_json::to_value(&self.dock) {
                let name = tr("arrange.moved", self.s.lang).to_string();
                self.config.layouts.insert(name, v);
            }
        } else {
            let width = self.window_w;
            self.dock = crate::shell::to_dock(&self.s, &self.t.shell, &self.u.sizes, width);
            for t in &mut self.tabs {
                if let Some(p) = t.parked.as_mut() {
                    p.dock = crate::shell::to_dock(&p.s, &p.ui.shell, &self.u.sizes, width);
                }
            }
        }
        self.u.fixed = on;
        self.config_dirty = true;
    }

    /// The theme chosen: put in place (the system's: followed from now on).
    pub fn set_theme(&mut self, ctx: &egui::Context, t: crate::prefs::Theme) {
        self.u.theme = t;
        ctx.set_theme(theme_preference(t));
        if t != crate::prefs::Theme::System {
            self.u.pal = theme::pal(t == crate::prefs::Theme::Dark);
        }
        self.config_dirty = true;
    }

    /// An arrangement by name: one of the app's ("standard", "list", "two"), or one kept (`kept:NAME`).
    pub fn arrange(&mut self, name: &str) {
        match name.strip_prefix("kept:") {
            None => {
                preset(name, &mut self.s, &mut self.u.sizes);
                if !self.u.fixed {
                    self.dock = crate::shell::to_dock(&self.s, &self.t.shell, &self.u.sizes, self.window_w);
                }
            }
            Some(n) => match self.config.layouts.get(n).and_then(kept_arrangement) {
                Some(Kept::Dock(mut d)) => {
                    adopt(&mut d, &mut self.s);
                    self.dock = *d;
                    self.u.fixed = false;
                }
                Some(Kept::Fixed(k, z)) => {
                    self.t.shell = k.put(&mut self.s.screen);
                    self.u.sizes = z;
                    self.u.fixed = true;
                }
                None => return,
            },
        }
        self.config_dirty = true;
    }

    /// The arrangement as it is kept by a name.
    pub(crate) fn keep_arrangement(&mut self) {
        let v = if self.u.fixed {
            serde_json::to_value(crate::config::FixedKept {
                fixed: crate::config::ShellKept::of(&self.t.shell, &self.s.screen),
                sizes: self.u.sizes,
            })
        } else {
            serde_json::to_value(&self.dock)
        };
        let Ok(v) = v else { return };
        let word = tr("ui.layout", self.s.lang);
        let n = (1..)
            .map(|k| format!("{word} {k}"))
            .find(|n| !self.config.layouts.contains_key(n))
            .unwrap_or_default();
        self.config.layouts.insert(n, v);
        self.config_dirty = true;
    }

    /// What the settings and the menus asked, done.
    pub(crate) fn asked(&mut self, ctx: &egui::Context) {
        use crate::prefs::Ask;
        for a in std::mem::take(&mut self.u.asks) {
            match a {
                Ask::Theme(t) => self.set_theme(ctx, t),
                Ask::Fixed(on) => self.set_fixed(on),
                Ask::Reset => {
                    let had = self.u.fixed;
                    self.set_fixed(true);
                    self.u.sizes = Default::default();
                    preset("standard", &mut self.s, &mut self.u.sizes);
                    let sh = &mut self.t.shell;
                    let settings = sh.settings;
                    *sh = Shell {
                        settings,
                        ..Default::default()
                    };
                    self.s.screen = Default::default();
                    let _ = had;
                    self.config_dirty = true;
                }
                Ask::Serve(on) => {
                    self.set_remote(ctx, on);
                    self.config.listen = on;
                    self.config_dirty = true;
                }
                Ask::Arrange(name) => self.arrange(&name),
                Ask::KeepLayout => self.keep_arrangement(),
                Ask::Synth(n) => {
                    self.t.shell.settings = None;
                    self.open_with(Command::OpenSynth { changes: n, lines: 16 }, None);
                }
            }
        }
        if std::mem::take(&mut self.u.keep) {
            self.config_dirty = true;
        }
        self.u.serving = self.remote.as_ref().map(|r| r.url());
    }

    /// Screenshots asked for (the view as PNG, --shot) as they arrive.
    fn screenshots(&mut self, ui: &egui::Ui) {
        let shots: Vec<Arc<egui::ColorImage>> = self
            .u
            .shots
            .lock()
            .map(|mut v| std::mem::take(&mut *v))
            .unwrap_or_default();
        for img in shots {
            let ppp = ui.ctx().pixels_per_point();
            let [w, h] = img.resolution();
            let rgba: Vec<u8> = img.pixels().iter().flat_map(|c| c.to_array()).collect();
            match self.u.shot_wanted.take() {
                Some((r, to)) => {
                    let x0 = ((r.left() * ppp).max(0.0) as usize).min(w);
                    let y0 = ((r.top() * ppp).max(0.0) as usize).min(h);
                    let cw = ((r.width() * ppp) as usize).min(w - x0);
                    let ch = ((r.height() * ppp) as usize).min(h - y0);
                    let px = crate::png::crop(&rgba, w, x0, y0, cw, ch);
                    let p = to.unwrap_or_else(|| default_dir().join("view.png"));
                    self.write_png(&p, &px, cw as u32, ch as u32);
                }
                None => {
                    if let Some(p) = self.args.shot.clone() {
                        self.write_png(&p, &rgba, w as u32, h as u32);
                        self.shot_done = true;
                    }
                }
            }
        }
    }

    fn write_png(&mut self, p: &std::path::Path, px: &[u8], w: u32, h: u32) {
        match std::fs::write(p, crate::png::encode(w, h, px)) {
            Ok(()) => self
                .u
                .message(format!("{}: {}", tr("msg.saved", self.s.lang), p.display()), false),
            Err(e) => self.u.message(format!("{}: {e}", p.display()), true),
        }
    }

    /// The status line (`status_bar`) of the tab in front.
    pub(crate) fn status_bar(&mut self, ui: &mut egui::Ui) {
        status_bar(ui, &mut self.ctx())
    }

    /// One frame (the tests' harness): the work behind (`tick`), then the window drawn (`draw`).
    pub fn frame(&mut self, ui: &mut egui::Ui) {
        self.tick(ui.ctx());
        self.draw(ui);
    }

    /// The work behind the window, every tab's: jobs, captures, the automation API's requests and events, what
    /// jobs made. eframe runs it before each frame and, while the window is hidden or minimised, alone (its
    /// `logic`): the API answers then too.
    pub fn tick(&mut self, ctx: &egui::Context) {
        if std::mem::take(&mut self.pending_init) {
            self.u.font = theme::install_fonts(ctx, false);
            ctx.set_theme(theme_preference(self.u.theme));
        }
        // the system's theme, followed as it changes
        if self.u.theme == crate::prefs::Theme::System {
            let dark = ctx.theme() == egui::Theme::Dark;
            if dark != self.u.pal.dark {
                self.u.pal = theme::pal(dark);
            }
        }
        let ctx = ctx.clone();
        self.take_read();
        self.take_written();
        // background work, every tab's (the one in front first)
        let front = self.active_key();
        let mut workers = self.workers.take();
        let mut capture_threads = self.capture_threads.take();
        let mut captured_in: Vec<u64> = vec![];
        {
            let mut all = self.sessions_mut();
            match &mut workers {
                Some(w) => w.pump(&mut all),
                None => {
                    for (_, s) in all.iter_mut() {
                        s.step_jobs(64);
                    }
                }
            }
            for (key, s) in all.iter_mut() {
                let captured = match &mut capture_threads {
                    Some(c) => c.pump(*key, s),
                    None => s.step_capture_tasks(),
                };
                if captured {
                    captured_in.push(*key);
                }
                // the capture running drawn as it comes
                s.pump_live();
                // the rules of automated actions, on what happened
                // (what they did drawn at once; while there are rules, looked at again within 200 ms even when nothing
                // else asks for a frame: a command's change, made after this pass, is then taken)
                if s.automate(crate::auto::unix_now()) > 0 {
                    ctx.request_repaint();
                } else if s.auto.rules.iter().any(|r| r.enabled) || s.auto.programs_running() > 0 {
                    ctx.request_repaint_after(std::time::Duration::from_millis(200));
                }
            }
        }
        self.workers = workers;
        self.capture_threads = capture_threads;
        for key in captured_in {
            if key == front {
                self.captured();
            } else if let Some(p) = self
                .tabs
                .iter_mut()
                .find(|t| t.key == key)
                .and_then(|t| t.parked.as_mut())
            {
                p.ui.waves.clear();
                let _ = p.s.apply(Command::Fit);
            }
        }
        // the automation API's requests answered (before the deliveries: a command waiting takes its own), and
        // what changed told to whoever listens
        self.pump_remote(&ctx);
        self.emit_events(&ctx);
        // what jobs made for the frontend (an export to save, annotations kept)
        while let Some(d) = self.s.take_delivery() {
            self.ctx().delivered(d);
        }
        // and every tab's behind (in the main window or in one of its own) at once, said with its name, in the
        // language and with the system's notices as every tab shares them (carried in first)
        for i in 0..self.tabs.len() {
            if self.tabs[i].parked.is_none() || !self.tab_session(i).is_some_and(|s| s.has_delivery()) {
                continue;
            }
            let name = self.tab_title(i).trim_end_matches(" •").to_string();
            let shared = self.shared_settings();
            let Some((mut cx, _)) = self.tab_parts(i) else { continue };
            shared.but_rules_of(cx.s).carry_into(cx.s);
            while let Some(d) = cx.s.take_delivery() {
                cx.delivered_from(d, Some(&name));
            }
        }
        // the definitions directories kept for the user when they changed
        let defs: Vec<String> = self.s.definitions.iter().map(|d| d.dir.clone()).collect();
        if self.config.definitions != defs {
            self.config.definitions = defs;
            self.config_dirty = true;
        }
        if self.config.drafts != self.s.drafts {
            self.config.drafts = self.s.drafts.clone();
            self.config_dirty = true;
        }
        // hidden, the work behind goes on at the jobs' pace (`logic` is called when a repaint is asked)
        if self.sessions_busy() || !self.remote_waits.is_empty() {
            ctx.request_repaint_after(JOBS_REPAINT);
        }
    }

    /// Whether any tab's jobs or capture run.
    fn sessions_busy(&self) -> bool {
        (0..self.tabs.len()).any(|i| self.tab_session(i).is_some_and(|s| s.busy() || s.capture.busy()))
    }

    /// The window drawn (eframe's `ui`): the bars, the tabs, the dock, the prompts, the tabs in windows of their own.
    pub fn draw(&mut self, ui: &mut egui::Ui) {
        let now = Instant::now();
        let cpu = crate::meter::thread_cpu_ms();
        if let Some(c0) = self.last_cpu.replace(cpu) {
            self.u.perf.acc[P_CPU] += cpu - c0;
        }
        let dt_ms = self.last_frame.map(|t| (now - t).as_secs_f32() * 1e3).unwrap_or(0.0);
        self.last_frame = Some(now);
        self.frames += 1;
        self.u.perf.frame(ui.input(|i| i.time), dt_ms);
        self.ppp = ui.ctx().pixels_per_point();
        let ctx = ui.ctx().clone();
        if let Some(text) = self.t.copy.take() {
            ctx.copy_text(text);
        }
        let front = self.active_key();
        // recordings asked to be opened from a tab's own window
        let later = std::mem::take(&mut self.open_later);
        self.open_paths(&later);
        // files another start of the app or the OS handed over
        self.take_inbox(&ctx);
        if self.s.doc.is_some() || self.s.run.is_some() {
            self.t.not_opened = None;
        }
        // the window closing with a recording kept nowhere else (in any tab): each asked first
        if ui.input(|i| i.viewport().close_requested())
            && !self.closing_app
            && (!self.writes.is_empty() || self.any_unsaved())
        {
            ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
            if self.quitting.is_none() {
                self.begin_quit();
            }
        }
        // the session told to quit (asked about the tab in front): the other tabs asked in turn
        if self.quitting.is_none() && self.s.take_quit() {
            self.begin_quit();
            if let Some(l) = self.quitting.as_mut() {
                l.retain(|k| *k != front);
            }
        }
        self.quit_step(&ctx);
        self.closing_step();
        self.keep_capture();
        self.keep_rules();
        self.track_opening();

        // files dropped on the window
        let dropped: Vec<String> = ui.input(|i| {
            i.raw
                .dropped_files
                .iter()
                .map(|f| f.path().to_string_lossy().to_string())
                .filter(|p| !p.is_empty())
                .collect()
        });
        // (each in a tab of its own)
        self.open_paths(&dropped);

        self.keys(ui);
        if let Some(b) = &mut self.bench {
            b.step(
                ui,
                &mut self.s,
                &mut self.u,
                &self.opening,
                &self.gpu,
                &self.present,
                &self.dock,
            );
            if b.done() && self.args.shot.is_none() {
                ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            }
        }
        self.shot(&ctx);

        self.watch_disk(&ctx);
        self.u.kept_layouts = self.config.layouts.keys().cloned().collect();
        let t_bars = Instant::now();
        egui::Panel::top("bar")
            .frame(
                egui::Frame::NONE
                    .fill(self.u.pal.panel)
                    .inner_margin(egui::Margin::symmetric(8, 5)),
            )
            .show(ui, |ui| self.top_bar(ui));
        if self.t.disk_changed {
            egui::Panel::top("disk").show(ui, |ui| self.disk_bar(ui));
        }
        egui::Panel::bottom("status").show(ui, |ui| self.status_bar(ui));
        self.u.perf.acc[P_BARS] += t_bars.elapsed().as_secs_f64() * 1e3;

        let t_dock = Instant::now();
        let sizes = self.u.sizes;
        egui::CentralPanel::default().frame(egui::Frame::NONE).show(ui, |ui| {
            self.window_w = ui.max_rect().width();
            let mut cx = Ctx {
                s: &mut self.s,
                u: &mut self.u,
                t: &mut self.t,
            };
            crate::shell::screen(ui, &mut cx, &mut self.dock, 0);
        });
        if self.u.sizes != sizes {
            self.config_dirty = true;
        }
        self.u.perf.acc[P_DOCK] += t_dock.elapsed().as_secs_f64() * 1e3;

        crate::panels::windows(&ctx, &mut self.ctx());
        self.prompts(&ctx);
        self.unsaved(&ctx);
        self.detached(&ctx);
        self.actions(&ctx);
        self.asked(&ctx);
        crate::summary::bring_forward(
            &mut Ctx {
                s: &mut self.s,
                u: &mut self.u,
                t: &mut self.t,
            },
            &mut self.dock,
        );
        for t in std::mem::take(&mut self.t.tabs_wanted) {
            self.show_tab(t);
        }
        self.screenshots(ui);
        // the tabs in windows of their own, each drawn from its own state
        self.tab_windows(&ctx);

        let title = match &self.s.doc {
            Some(d) => format!("WireSkein — {}", d.title),
            None => "WireSkein".into(),
        };
        if title != self.title {
            ctx.send_viewport_cmd(egui::ViewportCommand::Title(title.clone()));
            self.title = title;
        }
        // the main window's place kept for the next start (not a size asked for, a bench's or a picture's)
        if !self.args.size_given && self.bench.is_none() && self.args.shot.is_none() {
            let (outer, inner) = ctx.input(|i| (i.viewport().outer_rect, i.viewport().inner_rect));
            if let Some(inner) = inner {
                let place = crate::config::WindowPlace {
                    pos: outer.map(|r| [r.min.x, r.min.y]),
                    size: [inner.width(), inner.height()],
                };
                if self.config.main_window != Some(place) && place.sane().is_some() {
                    self.config.main_window = Some(place);
                    self.config_dirty = true;
                }
            }
        }
        // frames the bench measures, and a capture's, as fast as they come; jobs alone (the summaries, the analysis:
        // their progress) or the bench waiting for them at most at a screen's rate. Unthrottled (the bench's
        // present mode), the frames nothing asked for took the jobs' threads' CPU: 1e9's summaries 40 % longer
        // (gui study §17.9)
        let measuring = self.bench.as_ref().is_some_and(|b| !b.waiting());
        if (self.u.bench_running && measuring) || self.s.capture.busy() {
            ctx.request_repaint();
        } else if self.u.bench_running || self.s.busy() {
            ctx.request_repaint_after(JOBS_REPAINT);
        }
        if self.config_dirty && self.config_saved.elapsed().as_secs() >= 2 {
            self.save_config();
        }
        self.u.perf.acc[P_APP] += now.elapsed().as_secs_f64() * 1e3;
        if let Some(b) = &mut self.bench {
            b.after_frame(&ctx, self.u.perf.wave_vertices);
        }
    }

    /// The open file's stamp on its disk looked at about every second (a stat: another tool may write the file
    /// while it is open); the frame asked for again by then, so a change is told without input.
    fn watch_disk(&mut self, ctx: &egui::Context) {
        let on_disk = self.s.doc.as_ref().is_some_and(|d| d.disk.is_some());
        if !on_disk {
            self.t.disk_changed = false;
            return;
        }
        if self.t.disk_checked.is_none_or(|t| t.elapsed() >= DISK_POLL) {
            // read again by itself when that is on (what is unsaved asked about first)
            let long = self.u.reads_ahead && self.s.reads_long(&Command::Reload).is_some();
            let (changed, err) = if long {
                // (read on a thread of its own)
                let changed = self.s.file_changed_on_disk();
                if changed && self.s.reload_due() {
                    self.ctx().run(Command::Reload);
                }
                (changed, None)
            } else {
                self.s.watch_disk()
            };
            self.t.disk_changed = changed;
            if let Some(e) = err {
                self.u.message(e, true);
            }
            self.t.disk_checked = Some(Instant::now());
        }
        ctx.request_repaint_after(DISK_POLL);
    }

    /// The bar that tells the open file changed on its disk: reload (what is unsaved asked about first) or keep
    /// this one.
    fn disk_bar(&mut self, ui: &mut egui::Ui) {
        let lang = self.s.lang;
        let t = |k: &'static str| tr(k, lang);
        let mut cmd = None;
        ui.horizontal(|ui| {
            ui.label(RichText::new(t("disk.changed")).color(self.u.pal.alert).strong());
            if ui.button(t("disk.reload")).clicked() {
                cmd = Some(Command::Reload);
            }
            if ui.button(t("disk.keep")).clicked() {
                cmd = Some(Command::KeepOpenVersion);
            }
            let mut auto = self.s.auto_reload;
            if ui.checkbox(&mut auto, t("disk.auto")).changed() {
                cmd = Some(Command::SetAutoReload(auto));
            }
        });
        if let Some(c) = cmd {
            self.ctx().run(c);
            // looked at again at once (the question may wait; a reload read the file)
            self.t.disk_checked = None;
            self.t.disk_changed = self.s.file_changed_on_disk();
        }
    }

    /// The opening's times: the first picture, the summaries done, the analysis done.
    fn track_opening(&mut self) {
        let Some(at) = self.opening.at else { return };
        let since = at.elapsed().as_secs_f64();
        if self.opening.first_paint.is_none() && self.u.perf.drawn > 0 {
            self.opening.first_paint = Some(since);
        }
        if self.opening.summaries_s.is_none() && self.s.doc.as_ref().is_some_and(|d| d.summary_progress() >= 1.0) {
            self.opening.summaries_s = Some(since);
        }
        if self.opening.analysis_s.is_none() && self.s.analysis().is_some() {
            self.opening.analysis_s = Some(since);
        }
    }

    /// --shot: the whole window once everything is read (and the bench is over).
    fn shot(&mut self, ctx: &egui::Context) {
        if self.args.shot.is_none() {
            return;
        }
        if self.shot_done {
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            return;
        }
        let ready = self.opening.analysis_s.is_some()
            && self.opening.summaries_s.is_some()
            && self.bench.as_ref().is_none_or(|b| b.done());
        if ready && self.u.shot_wanted.is_none() && self.frames.is_multiple_of(30) {
            request_shot(ctx, &self.u.shots);
        }
        ctx.request_repaint();
    }

    /// The open and save prompts: a path typed or picked with the OS's dialog, the recent ones.
    pub(crate) fn prompts(&mut self, ctx: &egui::Context) {
        if let Some(p) = prompt_drawn(ctx, &mut self.ctx()) {
            self.prompt_go(p);
        }
    }

    /// A prompt's choice done for the tab in front (a file asked for in a tab's own window: opened in a tab of its
    /// own after the frame).
    pub(crate) fn prompt_go(&mut self, p: Prompt) {
        self.prompt_go_at(self.active_tab(), p)
    }

    /// A prompt's choice done for tab i from its own parts: a file saved from its session; one opened in the tab in
    /// front, or, chosen in a tab's own window, in a tab of its own after the frame (`open_later`).
    pub fn prompt_go_at(&mut self, i: usize, p: Prompt) {
        let files = match p {
            Prompt::Open { path } => vec![path],
            Prompt::Files(paths) => paths,
            Prompt::Save { what, path } => {
                let recording = what == SaveWhat::Recording;
                if recording && self.write_ahead(i, &path, SaveAsk::Prompt) {
                    return;
                }
                if let Some((mut cx, _)) = self.tab_parts(i)
                    && save_in(&mut cx, what, &path)
                    && recording
                {
                    self.lately(&path);
                }
                return;
            }
        };
        if i != self.active_tab() || self.in_window.is_some() {
            self.open_later.extend(files);
        } else {
            self.open_paths(&files);
        }
    }

    /// The session's question about a recording kept nowhere else: save (a capture to a file named here), discard
    /// or cancel; or, when a save found the file changed on the disk since it was read (`Reason::Changed`, nothing
    /// written): overwrite it anyway, save a copy (the file as it is now with these markers, at a path named here)
    /// or cancel. What waited (opening another, a new capture, closing) goes on once answered.
    pub(crate) fn unsaved(&mut self, ctx: &egui::Context) {
        if let Some(a) = unsaved_drawn(ctx, &mut self.ctx()) {
            self.answer_unsaved(a);
        }
    }

    /// The question answered; a recording asked to be opened, opened.
    pub fn answer_unsaved(&mut self, a: Answer) {
        self.answer_unsaved_at(self.active_tab(), a)
    }

    /// Tab i's question answered from its own parts (one in a window of its own too); what waited goes on in it.
    pub fn answer_unsaved_at(&mut self, i: usize, a: Answer) {
        let Some(key) = self.tabs.get(i).map(|t| t.key) else {
            return;
        };
        let writing = |w: &Write| w.key == key && matches!(w.what, SaveAsk::Answer(_));
        if self.writes.iter().any(writing) {
            // (answered already, and being written: let go of, or waited for)
            if a != Answer::Cancel {
                return;
            }
            self.writes.retain(|w| !writing(w));
            if let Some((cx, _)) = self.tab_parts(i) {
                cx.t.saving = false;
            }
        }
        if let Answer::Save { path: Some(p) } = &a
            && self.write_ahead(i, p.trim(), SaveAsk::Answer(a.clone()))
        {
            return;
        }
        self.answered_at(i, a)
    }

    /// The recording of tab i being saved to `path` written on a thread of its own first, when it is long; what was
    /// asked for (`what`) is done once it is (`take_written`). False: to be done now.
    fn write_ahead(&mut self, i: usize, path: &str, what: SaveAsk) -> bool {
        let Some(wake) = self.writer.clone() else { return false };
        let Some(key) = self.tabs.get(i).map(|t| t.key) else {
            return false;
        };
        let Some((cx, _)) = self.tab_parts(i) else { return false };
        let Some(mut w) = cx.s.save_ahead(path) else {
            return false;
        };
        let (tx, rx) = channel();
        let spawned = std::thread::Builder::new()
            .name("wireskein-save".into())
            .spawn(move || {
                w.run();
                // (nobody waits for it any more: what it wrote goes)
                let _ = tx.send(w);
                wake();
            });
        if spawned.is_err() {
            return false;
        }
        cx.t.saving = matches!(what, SaveAsk::Answer(_));
        let path = path.to_string();
        self.writes.push(Write { key, path, what, rx });
        true
    }

    /// The recordings written since put in their places, and what waited for them done.
    fn take_written(&mut self) {
        let mut k = 0;
        while k < self.writes.len() {
            let written = match self.writes[k].rx.try_recv() {
                Ok(w) => Some(w),
                Err(TryRecvError::Empty) => {
                    k += 1;
                    continue;
                }
                // (its thread is gone: written as it is saved)
                Err(TryRecvError::Disconnected) => None,
            };
            let Write { key, path, what, .. } = self.writes.remove(k);
            let Some(i) = self.tabs.iter().position(|t| t.key == key) else {
                // its tab was closed meanwhile: a save asked for is still done
                if let (SaveAsk::Prompt, Some(w)) = (what, written) {
                    match w.put() {
                        Ok(()) => self.lately(&path),
                        Err(e) => self.u.message(format!("{path}: {e}"), true),
                    }
                }
                continue;
            };
            let Some((mut cx, _)) = self.tab_parts(i) else { continue };
            cx.s.written(written);
            match what {
                SaveAsk::Prompt => {
                    if save_in(&mut cx, SaveWhat::Recording, &path) {
                        self.lately(&path);
                    }
                }
                SaveAsk::Answer(a) => {
                    cx.t.saving = false;
                    if cx.s.confirm().is_some() {
                        self.answered_at(i, a);
                    }
                }
            }
            // (not taken: the save was refused before it)
            if let Some(i) = self.tabs.iter().position(|t| t.key == key)
                && let Some((cx, _)) = self.tab_parts(i)
            {
                cx.s.written(None);
            }
        }
        self.u.writing = self.writes.first().map(|w| {
            let name = std::path::Path::new(&w.path).file_name();
            name.map_or(w.path.clone(), |n| n.to_string_lossy().into())
        });
    }

    /// `answer_unsaved_at`, whose recording is written.
    fn answered_at(&mut self, i: usize, a: Answer) {
        let cancel = a == Answer::Cancel;
        let t = Instant::now();
        let saved = match &a {
            Answer::Save { path } => path.clone(),
            _ => None,
        };
        let Some((mut cx, _)) = self.tab_parts(i) else { return };
        let before = cx.s.doc.as_ref().map(|d| d.generation);
        if !cx.run(Command::Unsaved(a)) {
            return;
        }
        if let Some(p) = saved {
            self.lately(p.trim());
        }
        let Some((cx, _)) = self.tab_parts(i) else { return };
        cx.t.unsaved_path = None;
        // another recording open than before
        let after = cx.s.doc.as_ref().map(|d| d.generation) != before && cx.s.doc.is_some();
        if cancel {
            cx.t.after_confirm = None;
        } else if after {
            let p = cx.t.after_confirm.take();
            self.opened_at(i, t, p);
        }
    }

    /// Results lists in windows of their own (`detached`) of the tab in front.
    pub(crate) fn detached(&mut self, ctx: &egui::Context) {
        let key = self.active_key();
        let mut cx = Ctx {
            s: &mut self.s,
            u: &mut self.u,
            t: &mut self.t,
        };
        detached(ctx, &mut cx, &mut self.dock, key)
    }
}

/// A long recording being written on a thread of its own before it is saved (`App::write_ahead`).
pub(crate) struct Write {
    /// its tab's key
    pub key: u64,
    path: String,
    pub what: SaveAsk,
    rx: Receiver<ahead::Writing>,
}

/// What asked for a recording to be saved, done once it is written: the prompt, or the answer to the question about
/// what is unsaved.
pub(crate) enum SaveAsk {
    Prompt,
    Answer(Answer),
}

/// A prompt's file written from a tab's parts (its session's range or capture, a text, bytes, a picture), said in
/// the status line. True when it was written.
pub(crate) fn save_in(cx: &mut Ctx, what: SaveWhat, path: &str) -> bool {
    let r = match what {
        SaveWhat::Text { text } => std::fs::write(path, text).map_err(|e| e.to_string()),
        SaveWhat::Bytes { bytes } => std::fs::write(path, &bytes[..]).map_err(|e| e.to_string()),
        SaveWhat::Range => cx.s.apply(Command::ExportRange { path: path.into() }).map(|_| ()),
        SaveWhat::MarkerFiles => {
            // (the session says how many were written: `Delivery::Note`)
            if let Err(e) = cx.s.apply(Command::ExportMarkerRanges { dir: path.into() }) {
                cx.u.message(e, true);
                return false;
            }
            return true;
        }
        SaveWhat::Recording => {
            cx.s.apply(Command::Capture(CaptureCmd::Save { path: path.into() }))
                .map(|_| ())
        }
        SaveWhat::Report => {
            cx.s.apply(Command::Capture(CaptureCmd::Report { path: path.into() }))
                .map(|_| ())
        }
        SaveWhat::Png { rgba, w, h } => {
            std::fs::write(path, crate::png::encode(w, h, &rgba)).map_err(|e| e.to_string())
        }
    };
    let ok = r.is_ok();
    match r {
        Ok(()) => cx.u.message(format!("{}: {path}", tr("msg.saved", cx.s.lang)), false),
        // (some name the file themselves)
        Err(e) if e.starts_with(path) => cx.u.message(e, true),
        Err(e) => cx.u.message(format!("{path}: {e}"), true),
    }
    ok
}

/// The path of a session's recording on a disk.
pub(crate) fn recording_path_of(s: &Session) -> Option<String> {
    match &s.doc.as_ref()?.source {
        wireskein_view::document::Source::Path(p) => Some(p.to_string_lossy().to_string()),
        _ => None,
    }
}

/// The status line: the device open, a tab's jobs (a click shows them) and capture (with their stops), its run, the
/// last message; at the right the time at the pointer (else at cursor A) and, for developers, the frame's pace and
/// the memory. Drawn from any tab's parts (`App::tab_parts`: a tab in a window of its own).
pub(crate) fn status_bar(ui: &mut egui::Ui, cx: &mut Ctx) {
    let pal = cx.u.pal;
    let lang = cx.s.lang;
    let t = |k: &'static str| tr(k, lang);
    let small = |text: String, c| RichText::new(text).color(c).small();
    ui.horizontal(|ui| {
        // the device
        let m = &cx.s.capture;
        let (mark, text) = match &m.device {
            Some(_) => {
                let name = cx.s.quick().into_iter().next().map(|q| q.value).unwrap_or_default();
                (pal.pass, t("status.connected").replace("{device}", &name))
            }
            None => (pal.dim, t("status.no_device").to_string()),
        };
        crate::look::dot(ui, mark);
        ui.label(small(text, pal.dim));
        ui.add_space(8.0);
        // the background work: how far, or that the analysis is done
        let jobs = cx.s.jobs();
        let live: Vec<_> = jobs
            .iter()
            .filter(|j| {
                matches!(
                    j.state,
                    wireskein_view::job::JobState::Pending | wireskein_view::job::JobState::Running
                )
            })
            .collect();
        let work = if live.is_empty() {
            cx.s.analysis().map(|a| {
                t(if a.error.is_some() {
                    "results.analysis_failed"
                } else {
                    "status.analysed"
                })
                .to_string()
            })
        } else {
            ui.spinner();
            let p = live.iter().map(|j| j.progress).sum::<f64>() / live.len() as f64;
            Some(format!("{} {} ({:.0} %)", t("panel.jobs"), live.len(), p * 100.0))
        };
        if let Some(w) = work
            && ui
                .add(egui::Button::new(small(w, pal.dim)).frame(false))
                .on_hover_text(t("status.jobs_tip"))
                .clicked()
        {
            cx.t.shell.jobs = !cx.t.shell.jobs;
        }
        if !live.is_empty() && ui.small_button("×").on_hover_text(t("ui.cancel")).clicked() {
            let _ = cx.s.apply(Command::CancelAllJobs);
        }
        if let Some(name) = &cx.u.reading {
            ui.spinner();
            ui.label(small(t("status.reading").replace("{name}", name), pal.text));
            if ui.small_button("×").on_hover_text(t("status.reading_stop")).clicked() {
                cx.u.stop_reading = true;
            }
        }
        if let Some(name) = &cx.u.writing {
            ui.spinner();
            ui.label(small(t("status.saving").replace("{name}", name), pal.text));
        }
        if let Some(p) = cx.s.capture.progress()
            && cx.s.capture.capturing()
        {
            ui.spinner();
            let at = p.fraction.map(|f| format!(" ({:.0} %)", f * 100.0)).unwrap_or_default();
            ui.label(
                RichText::new(format!(
                    "{}{at} · {}",
                    t("cap.state_running"),
                    crate::capture::fmt_bytes(p.bytes)
                ))
                .color(if p.losses > 0 { pal.fail } else { pal.text })
                .small(),
            );
        }
        if cx.s.doc.as_ref().is_some_and(|d| d.failed()) {
            ui.label(small(t("doc.lost").into(), pal.fail));
        }
        if let Some(r) = &cx.s.run {
            if let Some(p) = cx.s.run_progress() {
                let text = match cx.s.run_sections_judged() {
                    Some((d, n)) => format!("{} {:.0} % ({d} / {n})", t("job.verify"), p * 100.0),
                    None => format!("{} {:.0} %", t("job.verify"), p * 100.0),
                };
                ui.label(small(text, pal.dim));
            } else if r.error.is_some() {
                ui.label(small(t("ui.run_failed").into(), pal.fail));
            } else {
                ui.label(small(r.summary.clone(), pal.run(r.worst())));
            }
        }
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if cx.u.dev {
                if let Some(m) = crate::meter::rss_mb() {
                    ui.label(small(format!("{m:.0} MB"), pal.dim));
                }
                let (fps, avg) = cx.u.perf.fps();
                ui.label(small(
                    format!("{fps:.0} fps · {avg:.1} ms · {:.2} ms", cx.u.perf.wave_avg()),
                    pal.dim,
                ));
            }
            // where the pointer is (else cursor A), as the ruler writes it
            let at = cx.s.hover.map(|h| h.0).or(cx.s.cursors[0].map(|t| t as f64));
            if let Some(at) = at.filter(|_| cx.s.doc.is_some()) {
                ui.label(RichText::new(cx.s.axis().label(at)).monospace().small());
            }
            if let Some((m, err, at)) = &cx.u.status
                && at.elapsed().as_secs() < 12
            {
                ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                    let c = if *err { pal.fail } else { pal.text };
                    ui.add(egui::Label::new(small(m.clone(), c)).truncate())
                        .on_hover_text(m);
                });
            }
        });
    });
}

/// Keys: the palette's and the binding's first, else the keymap's commands; for any tab's parts. True when a key was
/// bound (the settings to keep).
pub(crate) fn keys(ui: &egui::Ui, cx: &mut Ctx) -> bool {
    let events: Vec<(egui::Key, egui::Modifiers)> = ui.input(|i| {
        i.events
            .iter()
            .filter_map(|e| match e {
                egui::Event::Key {
                    key,
                    pressed: true,
                    modifiers,
                    ..
                } => Some((*key, *modifiers)),
                _ => None,
            })
            .collect()
    });
    if cx.t.palette.is_some() {
        return false;
    }
    let mut bound = false;
    let typing = ui.ctx().egui_wants_keyboard_input();
    for (k, m) in events {
        if let Some(id) = cx.u.binding.clone() {
            if k == egui::Key::Escape {
                cx.u.binding = None;
            } else if let Some(c) = crate::keys::chords(k, m).into_iter().next() {
                let _ = cx.s.apply(Command::BindKey {
                    chord: c,
                    id: id.as_str().into(),
                });
                cx.u.binding = None;
                bound = true;
            }
            continue;
        }
        for c in crate::keys::chords(k, m) {
            if typing && !(c.ctrl || c.alt || k == egui::Key::Escape) {
                break;
            }
            // a field's own undo (Ctrl+Z / Ctrl+Y) is the field's, not the edits' (edit.undo)
            if typing && c.ctrl && !c.alt && matches!(k, egui::Key::Z | egui::Key::Y) {
                break;
            }
            if let Some(cmd) = cx.s.command_for_key(&c) {
                cx.run(cmd);
                break;
            }
        }
    }
    bound
}

/// The recordings a folder may hold to be opened all at once, each in a tab (the web's runs.ts).
const MANY: usize = 16;

/// What a path given opens: itself, or, a folder that is no test run (no run.json), the recordings directly in it by
/// name; why there is nothing to open in it.
fn recordings_in(p: &str, lang: Lang) -> Result<Vec<String>, String> {
    let dir = std::path::Path::new(p);
    if !dir.is_dir() || dir.join("run.json").exists() {
        return Ok(vec![p.into()]);
    }
    let is_recording = |f: &PathBuf| {
        let ext = f.extension().map(|x| x.to_string_lossy().to_lowercase());
        f.is_file()
            && ext.is_some_and(|x| match x.as_str() {
                // (an instrument's; not a firmware's)
                "bin" => wireskein_io::sniff_path(f).is_some(),
                x => ["wireskein", "sr", "vcd", "csv", "isf", "trc"].contains(&x),
            })
    };
    let mut files: Vec<PathBuf> = std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .filter_map(|e| Some(e.ok()?.path()))
        .filter(is_recording)
        .collect();
    let key = match files.len() {
        0 => "folder.none",
        n if n > MANY => "folder.many",
        _ => {
            files.sort();
            return Ok(files.iter().map(|f| f.to_string_lossy().into()).collect());
        }
    };
    let why = tr(key, lang).replace("{n}", &files.len().to_string());
    let name = dir.file_name().map_or(p.into(), |n| n.to_string_lossy());
    Err(tr("file.unread", lang).replace("{name}", &name).replace("{why}", &why))
}

/// A tab's prompt to open or save a file drawn, from any tab's parts; what was chosen given back to be done
/// (`App::prompt_go`).
pub(crate) fn prompt_drawn(ctx: &egui::Context, cx: &mut Ctx) -> Option<Prompt> {
    let p = cx.t.prompt.clone()?;
    let lang = cx.s.lang;
    let t = |k: &'static str| tr(k, lang);
    let (open, mut path) = match &p {
        Prompt::Files(_) => return cx.t.prompt.take(),
        Prompt::Open { path } => (true, path.clone()),
        Prompt::Save { path, .. } => (false, path.clone()),
    };
    let mut keep = true;
    let mut go = false;
    let mut chosen: Option<Vec<PathBuf>> = None;
    let dialogs = cx.u.dialogs;
    let pal = cx.u.pal;
    let recent = cx.u.recent.clone();
    egui::Window::new(if open { t("ui.open") } else { t("ui.save") })
        .collapsible(false)
        .resizable(true)
        .default_width(560.0)
        .anchor(egui::Align2::CENTER_TOP, [0.0, 80.0])
        .show(ctx, |ui| {
            ui.horizontal(|ui| {
                let r = ui.add(egui::TextEdit::singleline(&mut path).desired_width(420.0));
                if r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                    go = true;
                }
                // (a test run's folder, or one of recordings)
                if dialogs && open && ui.button(t("ui.browse_folder")).clicked() {
                    chosen = rfd::FileDialog::new().pick_folder().map(|f| vec![f]);
                }
                if dialogs && ui.button(t("ui.browse")).clicked() {
                    if open {
                        // (several chosen: each in a tab of its own)
                        chosen = rfd::FileDialog::new()
                            .add_filter(
                                "WireSkein",
                                &["wireskein", "sr", "vcd", "csv", "isf", "trc", "bin", "json"],
                            )
                            .pick_files();
                    } else {
                        let pb = PathBuf::from(&path);
                        let mut d = rfd::FileDialog::new();
                        if let Some(n) = pb.file_name() {
                            d = d.set_file_name(n.to_string_lossy());
                        }
                        if let Some(dir) = pb.parent() {
                            d = d.set_directory(dir);
                        }
                        if let Some(f) = d.save_file() {
                            path = f.to_string_lossy().into();
                            go = true;
                        }
                    }
                }
            });
            if matches!(p, Prompt::Save { .. }) {
                exists_said(ui, &pal, lang, &path);
            }
            if open {
                ui.label(RichText::new(t("ui.open_hint")).small());
                for r in &recent {
                    if ui.selectable_label(false, r).clicked() {
                        path = r.clone();
                        go = true;
                    }
                }
            }
            ui.horizontal(|ui| {
                if ui.button(if open { t("ui.open") } else { t("ui.save") }).clicked() {
                    go = true;
                }
                if ui.button(t("ui.cancel")).clicked() {
                    keep = false;
                }
            });
        });
    if let Some(files) = chosen {
        cx.t.prompt = None;
        return Some(Prompt::Files(
            files.iter().map(|f| f.to_string_lossy().into()).collect(),
        ));
    }
    let np = match p {
        Prompt::Save { what, .. } => Prompt::Save { what, path },
        Prompt::Open { .. } | Prompt::Files(_) => Prompt::Open { path },
    };
    if go {
        cx.t.prompt = None;
        return Some(np);
    }
    cx.t.prompt = keep.then_some(np);
    None
}

/// A tab's question about what is unsaved drawn (`App::unsaved`), from any tab's parts; the answer given back to
/// be done (`App::answer_unsaved`).
pub(crate) fn unsaved_drawn(ctx: &egui::Context, cx: &mut Ctx) -> Option<Answer> {
    let Some(c) = cx.s.confirm().cloned() else {
        cx.t.unsaved_path = None;
        return None;
    };
    let changed = c.reason == Reason::Changed;
    let lang = cx.s.lang;
    let t = |k: &'static str| tr(k, lang);
    if c.reason == Reason::Capturing {
        let mut answer = None;
        egui::Modal::new(egui::Id::unique("unsaved")).show(ctx, |ui| {
            ui.set_max_width(560.0);
            ui.heading(RichText::new(&c.unsaved.title).strong());
            ui.label(RichText::new(t("unsaved.capturing")).color(cx.u.pal.alert));
            ui.horizontal(|ui| {
                if ui.button(t("unsaved.stop_close")).clicked() {
                    answer = Some(Answer::Discard);
                }
                if ui.button(t("ui.cancel")).clicked() || ui.input(|i| i.key_pressed(egui::Key::Escape)) {
                    answer = Some(Answer::Cancel);
                }
            });
        });
        return answer;
    }
    let opened = cx.s.doc.as_ref().and_then(|d| match &d.source {
        wireskein_view::document::Source::Path(p) => Some(p.clone()),
        _ => None,
    });
    let mut path = cx.t.unsaved_path.clone().unwrap_or_else(|| match (&opened, changed) {
        // a copy beside the file that changed
        (Some(p), true) => {
            let stem = p
                .file_stem()
                .map(|s| s.to_string_lossy().to_string())
                .unwrap_or_default();
            free_path(p.with_file_name(format!("{stem}-copy.wireskein")))
        }
        _ => recording_path(cx.s),
    });
    let mut answer = None;
    let dialogs = cx.u.dialogs;
    let pal = cx.u.pal;
    egui::Modal::new(egui::Id::unique("unsaved")).show(ctx, |ui| {
        ui.set_max_width(560.0);
        ui.heading(t(if changed {
            "unsaved.changed_title"
        } else {
            "unsaved.title"
        }));
        ui.label(RichText::new(&c.unsaved.title).strong());
        if changed {
            ui.label(RichText::new(t("unsaved.changed")).color(pal.alert));
            ui.label(t("unsaved.changed_ask"));
            ui.label(RichText::new(t("unsaved.save_copy_hint")).small());
        }
        if c.unsaved.capture {
            ui.label(RichText::new(t("unsaved.capture")).color(pal.alert));
        }
        if c.unsaved.markers {
            ui.label(RichText::new(t("unsaved.markers")).color(pal.alert));
        }
        if c.unsaved.notes {
            ui.label(RichText::new(t("unsaved.notes")).color(pal.alert));
        }
        if c.unsaved.settings {
            ui.label(RichText::new(t("unsaved.settings")).color(pal.alert));
        }
        if c.unsaved.moved {
            ui.label(RichText::new(t("unsaved.moved")).color(pal.alert));
        }
        if c.unsaved.other_format {
            ui.label(t("unsaved.new_file"));
        }
        if c.then == Then::OpenCaptured {
            ui.label(t("unsaved.captured"));
        }
        if !changed {
            ui.label(t("unsaved.ask"));
        }
        if c.unsaved.new_file || changed {
            ui.horizontal(|ui| {
                ui.add(egui::TextEdit::singleline(&mut path).desired_width(420.0));
                if dialogs && ui.button(t("ui.browse")).clicked() {
                    let pb = PathBuf::from(&path);
                    let mut d = rfd::FileDialog::new();
                    if let Some(n) = pb.file_name() {
                        d = d.set_file_name(n.to_string_lossy());
                    }
                    if let Some(dir) = pb.parent() {
                        d = d.set_directory(dir);
                    }
                    if let Some(f) = d.save_file() {
                        path = f.to_string_lossy().into();
                    }
                }
            });
            exists_said(ui, &pal, lang, &path);
        }
        ui.horizontal(|ui| {
            if cx.t.saving {
                ui.spinner();
                let name = std::path::Path::new(path.trim()).file_name();
                let name = name.map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
                ui.label(t("status.saving").replace("{name}", &name));
            } else if changed {
                if ui.button(t("unsaved.overwrite")).clicked() {
                    answer = Some(Answer::Overwrite);
                }
                if ui.button(RichText::new(t("unsaved.save_copy")).strong()).clicked() {
                    answer = Some(Answer::SaveCopy {
                        path: Some(path.clone()),
                    });
                }
            } else {
                if ui.button(RichText::new(t("unsaved.save")).strong()).clicked() {
                    answer = Some(Answer::Save {
                        path: c.unsaved.new_file.then(|| path.clone()),
                    });
                }
                if ui.button(t("unsaved.discard")).clicked() {
                    answer = Some(Answer::Discard);
                }
            }
            if c.can_cancel() && (ui.button(t("ui.cancel")).clicked() || ui.input(|i| i.key_pressed(egui::Key::Escape)))
            {
                answer = Some(Answer::Cancel);
            }
        });
    });
    cx.t.unsaved_path = Some(path);
    answer
}

/// A recording's title as the name of the .wireskein it is saved to: a capture's as it is (`demo-buses-1.wireskein`,
/// `wireskein_view::capture::capture_name`), another's without its extension, in letters, digits, `-`, `_` and `.`.
pub(crate) fn wireskein_name(title: &str) -> String {
    if title.ends_with(".wireskein") && !title.contains(['/', '\\']) {
        return title.to_string();
    }
    let stem = std::path::Path::new(title)
        .file_stem()
        .map(|s| s.to_string_lossy().to_string())
        .unwrap_or_default();
    let name = stem.replace(|c: char| !(c.is_ascii_alphanumeric() || c == '_' || c == '.'), "-");
    let name = name.trim_matches('-');
    format!("{}.wireskein", if name.is_empty() { "capture" } else { name })
}

/// The prompt that asks where the recording is saved that is in no WireSkein file yet (`recording_path`).
pub(crate) fn save_recording_prompt(s: &Session) -> Prompt {
    Prompt::Save {
        what: SaveWhat::Recording,
        path: recording_path(s),
    }
}

/// The prompt that asks where what was said to the device is written.
pub(crate) fn save_report_prompt() -> Prompt {
    Prompt::Save {
        what: SaveWhat::Report,
        path: free_path(default_dir().join("device-report.zip")),
    }
}

/// Where a recording in no WireSkein file yet is offered to be saved, under a name no file has: a capture's is named
/// as its tab is (`demo-buses-1.wireskein`, the name the core gives it: the same in the web; the numbers begin again
/// with each start of the app, so an earlier day's file may have it); one opened from another format's file goes
/// beside it, under its name.
pub(crate) fn recording_path(s: &Session) -> String {
    let title = s.doc.as_ref().map(|d| d.title.as_str()).unwrap_or_default();
    free_path(match recording_path_of(s) {
        Some(p) => std::path::Path::new(&p).with_extension("wireskein"),
        None => default_dir().join(wireskein_name(title)),
    })
}

/// The path, or when there is a file of that name one with a number after it (`x-2.wireskein`) that has none.
pub(crate) fn free_path(p: PathBuf) -> String {
    let stem = p
        .file_stem()
        .map(|s| s.to_string_lossy().to_string())
        .unwrap_or_default();
    let ext = p
        .extension()
        .map(|e| format!(".{}", e.to_string_lossy()))
        .unwrap_or_default();
    let free = std::iter::once(p.clone())
        .chain((2..1000).map(|n| p.with_file_name(format!("{stem}-{n}{ext}"))))
        .find(|p| !p.exists());
    free.unwrap_or(p).to_string_lossy().into()
}

/// Said under a path to save to when there is a file of that name.
fn exists_said(ui: &mut egui::Ui, pal: &Pal, lang: Lang, path: &str) {
    if std::path::Path::new(path.trim()).is_file() {
        ui.label(RichText::new(tr("save.exists", lang)).color(pal.alert).small());
    }
}

pub(crate) use crate::shell::show_in;

/// A theme chosen dark or light, and as egui follows it.
fn dark_theme(dark: bool) -> crate::prefs::Theme {
    if dark {
        crate::prefs::Theme::Dark
    } else {
        crate::prefs::Theme::Light
    }
}

fn theme_preference(t: crate::prefs::Theme) -> egui::ThemePreference {
    match t {
        crate::prefs::Theme::Dark => egui::ThemePreference::Dark,
        crate::prefs::Theme::Light => egui::ThemePreference::Light,
        crate::prefs::Theme::System => egui::ThemePreference::System,
    }
}

/// An arrangement kept by a name: a dock (moved as wanted; every one kept by a version before is one), or the fixed
/// one with its sizes.
enum Kept {
    Dock(Box<DockState<Tab>>),
    Fixed(crate::config::ShellKept, crate::shell::Sizes),
}

fn kept_arrangement(v: &serde_json::Value) -> Option<Kept> {
    if let Ok(k) = serde_json::from_value::<crate::config::FixedKept>(v.clone()) {
        return Some(Kept::Fixed(k.fixed, k.sizes));
    }
    serde_json::from_value(v.clone()).ok().map(|d| Kept::Dock(Box::new(d)))
}

/// Results lists in windows of their own (the OS's; closed: back into the dock), of any tab's parts (`key`: the
/// tab's).
pub(crate) fn detached(ctx: &egui::Context, cx: &mut Ctx, dock: &mut DockState<Tab>, key: u64) {
    for l in std::mem::take(&mut cx.t.detach) {
        if !cx.u.fixed
            && let Some(i) = dock.find_tab(&Tab::List(l))
        {
            dock.remove_tab(i);
        }
        if !cx.t.os_lists.contains(&l) {
            cx.t.os_lists.push(l);
        }
    }
    let mut back = vec![];
    for l in cx.t.os_lists.clone() {
        let vid = egui::ViewportId::from_hash_of(("list-window", key, l));
        let title = format!("{} {l}", tr("panel.list", cx.s.lang));
        let close = ctx.show_viewport_immediate(
            vid,
            egui::ViewportBuilder::default()
                .with_title(title)
                .with_inner_size([640.0, 760.0]),
            |ui, _| {
                egui::CentralPanel::default().show(ui, |ui| crate::list::show(ui, cx, ListId(l)));
                ui.input(|i| i.viewport().close_requested())
            },
        );
        if close {
            back.push(l);
        }
    }
    for l in back {
        cx.t.os_lists.retain(|x| *x != l);
        if !cx.u.fixed {
            dock.push_to_focused_leaf(Tab::List(l));
        }
    }
}

/// A panel drawn, its time taken (the bench's breakdown).
pub(crate) fn panel_ui(ui: &mut egui::Ui, cx: &mut Ctx, tab: &Tab) {
    let t = Instant::now();
    match tab {
        Tab::Wave(v) => return crate::wave::show(ui, cx, ViewId(*v)),
        Tab::List(l) => crate::list::show(ui, cx, ListId(*l)),
        other => crate::panels::panel(ui, cx, other),
    }
    let part = match tab {
        Tab::List(_) => P_LIST,
        Tab::Measure | Tab::Detail => P_MEASURE,
        _ => P_OTHER_TABS,
    };
    cx.u.perf.acc[part] += t.elapsed().as_secs_f64() * 1e3;
}

pub(crate) struct Viewer<'a, 'b> {
    pub(crate) cx: Ctx<'a>,
    pub(crate) added: &'b mut Vec<Tab>,
    /// the ids' own part (a tab in a window of its own: its key; the main window: 0)
    pub(crate) salt: u64,
}

impl TabViewer for Viewer<'_, '_> {
    type Tab = Tab;
    fn id(&mut self, tab: &mut Tab) -> egui::Id {
        if self.salt == 0 {
            egui::Id::unique(("tab", format!("{tab:?}")))
        } else {
            egui::Id::unique(("tab", self.salt, format!("{tab:?}")))
        }
    }
    fn title(&mut self, tab: &mut Tab) -> egui::WidgetText {
        let name = tr(tab.text_key(), self.cx.s.lang);
        match tab {
            Tab::Wave(v) => format!("{name} {v}").into(),
            Tab::List(l) => {
                let s = &*self.cx.s;
                let what = s
                    .list(ListId(*l))
                    .zip(s.analysis())
                    .and_then(|(m, a)| {
                        let c = a.claims.get(m.claim)?;
                        Some(wireskein_view::lane_info::ann_label(c, m.layer, s.lang))
                    })
                    .unwrap_or_default();
                format!("{name} {l} {what}").into()
            }
            Tab::Terminal(x) => format!("{name} {x}").into(),
            _ => name.into(),
        }
    }
    fn ui(&mut self, ui: &mut egui::Ui, tab: &mut Tab) {
        panel_ui(ui, &mut self.cx, tab);
    }
    fn scroll_bars(&self, tab: &Tab) -> [bool; 2] {
        match tab {
            Tab::Wave(_) | Tab::List(_) | Tab::Terminal(_) => [false, false],
            _ => [false, true],
        }
    }
    fn on_close(&mut self, tab: &mut Tab) -> OnCloseResponse {
        match tab {
            Tab::Wave(v) if self.cx.s.views.len() > 1 => {
                self.cx.run(Command::CloseView(ViewId(*v)));
            }
            Tab::List(l) if self.cx.s.lists.len() > 1 => {
                self.cx.run(Command::CloseList(ListId(*l)));
            }
            Tab::Wave(_) | Tab::List(_) => return OnCloseResponse::Ignore,
            Tab::Stats => crate::shell::closed(&mut self.cx, tab),
            Tab::Terminal(x) => {
                self.cx
                    .run(Command::CloseTerminal(wireskein_view::terminal::TermId(*x)));
            }
            _ => {}
        }
        OnCloseResponse::Close
    }
    fn add_popup(&mut self, ui: &mut egui::Ui, _path: egui_dock::NodePath) {
        ui.set_min_width(160.0);
        let lang = self.cx.s.lang;
        if ui.button(tr("panel.wave", lang)).clicked() {
            let focus = self.cx.s.focus;
            self.cx.run(Command::AddView);
            let id = self.cx.s.focus.0;
            self.cx.run(Command::FocusView(focus));
            self.added.push(Tab::Wave(id));
        }
        if ui.button(tr("panel.list", lang)).clicked() {
            self.cx.run(Command::AddList);
            if let Some(l) = self.cx.s.lists.last() {
                self.added.push(Tab::List(l.id.0));
            }
        }
        if ui.button(tr("panel.terminal", lang)).clicked() {
            self.cx.run(Command::AddTerminal { source: None });
            if let Some(t) = self.cx.s.terminals.last() {
                self.added.push(Tab::Terminal(t.id.0));
            }
        }
        for t in Tab::SINGLE {
            if ui.button(tr(t.text_key(), lang)).clicked() {
                self.added.push(t);
            }
        }
    }
}

impl eframe::App for App {
    fn logic(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.tick(ctx);
    }
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        self.draw(ui);
    }
    fn on_exit(&mut self) {
        self.keep_every_tab_channels();
        self.save_config();
        // a program serving the items of one's own (Python's) stopped
        wireskein_view::custom::stop_every();
        wireskein_view::drafts::stop();
    }
}
