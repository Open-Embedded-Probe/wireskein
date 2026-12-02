//! `--bench OUT.txt`: the prototype's bench (bench/notes/2026-11-25-gui-study.ja.md §9.6, §14, §17) run on this
//! app, so its lines compare with the prototype's: once the recording is read (its summaries and its analysis),
//! eight zooms of the first waveform view from the whole recording in (each 96 frames at most, or 3 s once 24 are
//! in, the view moved 7 px a frame), then a zoom sweep (6 % a frame); the median fps, the frame's p50 / p95, the
//! waveform's CPU; the opening's times, the GPU and present mode, how the meter measures (`# meter:`); the main
//! thread's CPU and the memory; the frame's parts and every profiling span over the run.

use crate::app::{Opening, P_APP, P_BARS, P_CPU, P_LIST, P_MEASURE, P_MINIMAP, P_N, P_OTHER_TABS, P_WAVE, Tab, Ui};
use eframe::egui;
use egui_dock::DockState;
use std::path::PathBuf;
use std::time::Instant;
use wireskein_view::command::Command;
use wireskein_view::{MemSize, Session, Viewport};

enum Phase {
    Wait,
    Zoom(usize, u32),
    Sweep(u32),
    Done,
}

#[derive(Clone, Copy, Default)]
struct Counts {
    shapes: usize,
    vertices: usize,
    triangles: usize,
    prims: usize,
    wave_vertices: usize,
    tess_ms: f64,
}

type Prof = crate::prof::Totals;

pub struct Bench {
    out: PathBuf,
    phase: Phase,
    zooms: Vec<f64>,
    samples: Vec<f32>,
    wave: Vec<f32>,
    lines: Vec<String>,
    parts: Vec<String>,
    t0: Instant,
    last: Option<Instant>,
    mark: Option<(Instant, Prof, [f64; P_N])>,
    counts: Option<Counts>,
    whole: Option<Prof>,
    want_count: bool,
    cpu_check: Option<crate::meter::Check>,
}

/// The spans read for the breakdown (names as `prof` shortens them).
const SPANS: [(&str, &str); 13] = [
    ("frame", "WgpuWinitRunning<'_>::run_ui_and_paint"),
    ("prepare", "Prepare"),
    ("egui", "Context::run_dyn"),
    ("tessellate", "Context::tessellate"),
    ("paint", "Painter::paint_and_update_textures"),
    ("upload", "Renderer::update_buffers"),
    ("texture", "Renderer::update_texture"),
    ("encode", "Renderer::render"),
    ("finish", "CommandEncoder::finish"),
    ("acquire", "get_current_texture"),
    ("submit", "Queue::submit"),
    ("present", "present"),
    ("maintain", "Device::maintain"),
];

fn parts_header() -> Vec<String> {
    let mut h = String::from("| view | frames | dt | ");
    for (k, _) in SPANS {
        h += &format!("{k} | ");
    }
    h += "main CPU | App::ui | wave | minimap | list | measure | other tabs | bars | gap | shapes | vertices | triangles | prims | wave vertices | tess (own) |";
    let n = h.matches('|').count() - 1;
    vec![h, format!("|{}", "---|".repeat(n))]
}

#[allow(clippy::too_many_arguments)]
fn parts_row(
    label: &str,
    frames: usize,
    dt_ms: f64,
    a: &Prof,
    b: &Prof,
    acc0: &[f64; P_N],
    acc1: &[f64; P_N],
    c: Option<Counts>,
) -> String {
    let f = frames.max(1) as f64;
    let mut r = format!("| {label} | {frames} | {dt_ms:.2} | ");
    let mut frame_ms = 0.0;
    for (k, name) in SPANS {
        let ms = crate::prof::between(a, b, name).0 * 1e3 / f;
        if k == "frame" {
            frame_ms = ms;
        }
        let ms = if k == "tessellate" {
            ms - c.map(|c| c.tess_ms).unwrap_or(0.0) / f
        } else {
            ms
        };
        r += &format!("{ms:.2} | ");
    }
    let d = |i: usize| (acc1[i] - acc0[i]) / f;
    r += &format!(
        "{:.2} | {:.2} | {:.2} | {:.2} | {:.2} | {:.2} | {:.2} | {:.2} | {:.2} | ",
        d(P_CPU),
        d(P_APP),
        d(P_WAVE),
        d(P_MINIMAP),
        d(P_LIST),
        d(P_MEASURE),
        d(P_OTHER_TABS),
        d(P_BARS),
        dt_ms - frame_ms
    );
    match c {
        Some(c) => {
            r += &format!(
                "{} | {} | {} | {} | {} | {:.2} |",
                c.shapes, c.vertices, c.triangles, c.prims, c.wave_vertices, c.tess_ms
            )
        }
        None => r += "– | – | – | – | – | – |",
    }
    r
}

/// The frame's shapes (copied out of egui's layers) tessellated as eframe will: shapes, vertices, triangles.
fn count_shapes(ctx: &egui::Context, wave_vertices: usize) -> Counts {
    let shapes = ctx.graphics(|g| g.clone()).drain(&[], &Default::default());
    let n = shapes.len();
    let t = Instant::now();
    let prims = ctx.tessellate(shapes, ctx.pixels_per_point());
    let tess_ms = t.elapsed().as_secs_f64() * 1e3;
    let mut c = Counts {
        shapes: n,
        prims: prims.len(),
        wave_vertices,
        tess_ms,
        ..Default::default()
    };
    for p in &prims {
        if let egui::epaint::Primitive::Mesh(m) = &p.primitive {
            c.vertices += m.vertices.len();
            c.triangles += m.indices.len() / 3;
        }
    }
    c
}

/// The present mode `--present` names (the bench: no vsync unless asked).
pub fn present_mode(name: Option<&str>, unthrottled: bool) -> eframe::wgpu::PresentMode {
    use eframe::wgpu::PresentMode as P;
    match name {
        Some("fifo") => P::Fifo,
        Some("immediate") => P::Immediate,
        Some("mailbox") => P::Mailbox,
        Some("auto") => P::AutoVsync,
        Some("novsync") => P::AutoNoVsync,
        _ if unthrottled => P::AutoNoVsync,
        _ => P::AutoVsync,
    }
}

/// The present mode asked for and the one the surface gets (as the prototype tells it).
pub fn present_info(
    cc: &eframe::CreationContext,
    rs: &eframe::egui_wgpu::RenderState,
    args: &crate::args::Args,
) -> String {
    use eframe::wgpu::{self, PresentMode as P};
    let asked = present_mode(args.present.as_deref(), args.bench.is_some());
    let latency = args.latency.unwrap_or(1);
    let modes = if rs.adapter.get_info().backend == wgpu::Backend::Gl {
        None
    } else {
        // SAFETY: the window (cc's) outlives the surface, dropped at the end of this expression
        unsafe { wgpu::SurfaceTargetUnsafe::from_display_and_window(cc, cc) }
            .ok()
            .and_then(|t| unsafe { rs.instance.create_surface_unsafe(t) }.ok())
            .map(|s| s.get_capabilities(&rs.adapter).present_modes)
    };
    let got = modes.as_ref().map(|m| {
        if m.contains(&asked) {
            Some(asked)
        } else {
            let rule: &[P] = match asked {
                P::AutoVsync => &[P::FifoRelaxed, P::Fifo],
                P::AutoNoVsync => &[P::Immediate, P::Mailbox, P::Fifo],
                _ => &[],
            };
            rule.iter().copied().find(|x| m.contains(x))
        }
    });
    let held = match got {
        Some(Some(P::Fifo | P::FifoRelaxed)) => "vsync ON: frames held to the screen's refresh",
        Some(Some(P::Immediate)) => "vsync off, tearing allowed",
        Some(Some(P::Mailbox)) => "vsync off, the newest frame shown without tearing",
        Some(None) => "the surface has no such mode: wgpu cannot configure it",
        _ => "not known",
    };
    format!(
        "asked {asked:?} -> {} ({held}); the surface's modes {}; frame latency {latency} (eframe's desired_maximum_frame_latency)",
        match got {
            Some(Some(m)) => format!("{m:?}"),
            Some(None) => "none".into(),
            None => "?".into(),
        },
        modes.map(|m| format!("{m:?}")).unwrap_or("? (GL: not asked)".into())
    )
}

impl Bench {
    pub fn new(out: PathBuf) -> Bench {
        Bench {
            out,
            phase: Phase::Wait,
            zooms: vec![1.0, 1e1, 1e2, 1e3, 1e4, 1e5, 1e6, 1e7],
            samples: vec![],
            wave: vec![],
            lines: vec![],
            parts: parts_header(),
            t0: Instant::now(),
            last: None,
            mark: None,
            counts: None,
            whole: None,
            want_count: false,
            cpu_check: None,
        }
    }

    /// Still waiting for the recording (its summaries and analysis) before the frames it measures.
    pub fn waiting(&self) -> bool {
        matches!(self.phase, Phase::Wait)
    }
    pub fn done(&self) -> bool {
        matches!(self.phase, Phase::Done)
    }

    /// A frame of the bench, before the panels are drawn: the first view put where the phase wants it.
    #[allow(clippy::too_many_arguments)]
    pub fn step(
        &mut self,
        ui: &egui::Ui,
        s: &mut Session,
        u: &mut Ui,
        o: &Opening,
        gpu: &str,
        present: &str,
        _dock: &DockState<Tab>,
    ) {
        let now = Instant::now();
        let dt_ms = self.last.map(|t| (now - t).as_secs_f32() * 1e3).unwrap_or(0.0);
        self.last = Some(now);
        let Some(d) = &s.doc else { return };
        let n = d.n_ticks;
        let head = format!(
            "{} ({} lines, {} changes, {} ticks)",
            d.title,
            d.lines.len(),
            d.total_edges,
            d.n_ticks
        );
        let view = s.views[0].id;
        let w = s.views[0].vp.width;
        let ready = o.first_paint.is_some() && o.summaries_s.is_some() && o.analysis_s.is_some();
        const WARM: u32 = 6;
        let enough = |f: u32, b: &Bench| {
            f >= 95 || f >= WARM + 24 && b.mark.as_ref().is_some_and(|m| m.0.elapsed().as_secs_f32() > 3.0)
        };
        let perf_acc = u.perf.acc;
        let wave_avg = u.perf.wave_avg();
        let set = |s: &mut Session, vp: Viewport| {
            if s.focus != view {
                let _ = s.apply(Command::FocusView(view));
            }
            let _ = s.apply(Command::SetViewport(vp.clamped(n)));
        };
        match self.phase {
            Phase::Wait => {
                if ready || self.t0.elapsed().as_secs() > 600 {
                    let ms = |x: Option<f64>| x.map(|s| format!("{:.0} ms", s * 1e3)).unwrap_or("-".into());
                    let secs = |x: Option<f64>| x.map(|s| format!("{s:.2} s")).unwrap_or("-".into());
                    self.lines.push(format!(
                        "# {head}: first paint {}, read {:.0} ms, summaries {}, analysis {}",
                        ms(o.first_paint),
                        o.read_ms,
                        secs(o.summaries_s),
                        secs(o.analysis_s)
                    ));
                    let r = ui.ctx().content_rect();
                    self.lines.push(format!(
                        "# window {:.0}x{:.0} pt, {:.2} px/pt, waveform {:.0} pt wide",
                        r.width(),
                        r.height(),
                        ui.ctx().pixels_per_point(),
                        w
                    ));
                    self.lines.push(format!("# gpu: {gpu}"));
                    self.lines.push(format!("# present: {present}"));
                    self.lines.push(format!(
                        "# meter: {}; this program built {}",
                        crate::meter::method(),
                        crate::meter::exe_time()
                    ));
                    self.lines
                        .push(format!("# app: wireskein-gui {}", env!("CARGO_PKG_VERSION")));
                    self.lines
                        .push("| ticks/px | fps (median) | frame ms p50 / p95 | waveform CPU ms |".into());
                    self.lines.push("|---|---|---|---|".into());
                    self.whole = Some(crate::prof::snapshot());
                    self.cpu_check = Some(crate::meter::check());
                    self.phase = Phase::Zoom(0, 0);
                }
            }
            Phase::Zoom(zi, f) => {
                if f == WARM {
                    self.mark = Some((Instant::now(), crate::prof::snapshot(), perf_acc));
                }
                if f > WARM {
                    self.samples.push(dt_ms);
                    self.wave.push(wave_avg);
                }
                if f == WARM + 12 {
                    self.want_count = true;
                }
                let fit = Viewport::fit(n, w.max(100.0));
                let mut vp = fit.zoomed(self.zooms[zi], w * 0.37);
                vp.t0 += f as f64 * 7.0 * vp.tpp;
                set(s, vp);
                if f > WARM && enough(f, self) {
                    let mut smp = std::mem::take(&mut self.samples);
                    smp.sort_by(|a, b| a.total_cmp(b));
                    let p = |q: f32| smp[((smp.len() - 1) as f32 * q) as usize];
                    // the waveform panels' time over this zoom's frames (the prototype took a rolling mean of the
                    // last 120 frames, which reached back into the frames before when a zoom had fewer)
                    let wv = match &self.mark {
                        Some((_, _, acc0)) => ((perf_acc[P_WAVE] - acc0[P_WAVE]) / smp.len().max(1) as f64) as f32,
                        None => self.wave.iter().sum::<f32>() / self.wave.len().max(1) as f32,
                    };
                    self.wave.clear();
                    self.lines.push(format!(
                        "| {:.3} | {:.0} | {:.1} / {:.1} | {:.2} |",
                        vp.tpp,
                        1000.0 / p(0.5),
                        p(0.5),
                        p(0.95),
                        wv
                    ));
                    if let Some((_, pa, acc0)) = self.mark.take() {
                        let pb = crate::prof::snapshot();
                        let dt = smp.iter().sum::<f32>() as f64 / smp.len().max(1) as f64;
                        self.parts.push(parts_row(
                            &format!("{:.3} t/px", vp.tpp),
                            smp.len(),
                            dt,
                            &pa,
                            &pb,
                            &acc0,
                            &perf_acc,
                            self.counts.take(),
                        ));
                    }
                    let next = zi + 1 < self.zooms.len() && self.zooms[zi + 1] <= n as f64 * 20.0 / w as f64;
                    self.phase = if next { Phase::Zoom(zi + 1, 0) } else { Phase::Sweep(0) };
                } else {
                    self.phase = Phase::Zoom(zi, f + 1);
                }
            }
            Phase::Sweep(f) => {
                if f == 3 {
                    self.mark = Some((Instant::now(), crate::prof::snapshot(), perf_acc));
                }
                if f > 3 {
                    self.samples.push(dt_ms);
                }
                if f == 60 {
                    self.want_count = true;
                }
                let fit = Viewport::fit(n, w.max(100.0));
                let vp = fit.zoomed(1.06f64.powi(f as i32), w * 0.37);
                set(s, vp);
                let long = self.mark.as_ref().is_some_and(|m| m.0.elapsed().as_secs_f32() > 12.0);
                if f >= 240 || vp.tpp < 0.05 || long && f > 30 {
                    let mut smp = std::mem::take(&mut self.samples);
                    smp.sort_by(|a, b| a.total_cmp(b));
                    let p = |q: f32| smp[((smp.len() - 1) as f32 * q) as usize];
                    self.lines.push(format!(
                        "zoom sweep (6 %/frame, {} frames): frame ms p50 {:.1}, p95 {:.1}, max {:.1}",
                        smp.len(),
                        p(0.5),
                        p(0.95),
                        smp[smp.len() - 1]
                    ));
                    if let Some((_, pa, acc0)) = self.mark.take() {
                        let pb = crate::prof::snapshot();
                        let dt = smp.iter().sum::<f32>() as f64 / smp.len().max(1) as f64;
                        self.parts.push(parts_row(
                            "sweep",
                            smp.len(),
                            dt,
                            &pa,
                            &pb,
                            &acc0,
                            &perf_acc,
                            self.counts.take(),
                        ));
                    }
                    let model: usize = s
                        .doc
                        .as_ref()
                        .map(|d| {
                            d.lines
                                .iter()
                                .map(|l| l.src.mem_bytes() + l.lod().mem_bytes())
                                .sum::<usize>()
                                + d.analog.iter().map(|a| a.mem_bytes()).sum::<usize>()
                        })
                        .unwrap_or(0);
                    self.lines.push(format!(
                        "memory: model {:.0} MB, rss {:.0} MB",
                        model as f64 / 1e6,
                        crate::meter::rss_mb().unwrap_or(f64::NAN)
                    ));
                    if let Some(c) = &self.cpu_check {
                        self.lines.push(c.report());
                    }
                    self.lines.push(String::new());
                    self.lines.push(
                        "## the frame's parts (ms a frame, mean; dt = between frames; gap = dt - frame: the event loop and waits outside eframe's paint)"
                            .into(),
                    );
                    self.lines.append(&mut self.parts);
                    if let Some(w0) = &self.whole {
                        self.lines.push(String::new());
                        self.lines
                            .push("## every span over the run (ms in all, calls; inclusive, the main thread)".into());
                        for (name, secs, calls) in crate::prof::all_between(w0, &crate::prof::snapshot())
                            .into_iter()
                            .take(60)
                        {
                            self.lines.push(format!("{:9.1} ms {:7}  {name}", secs * 1e3, calls));
                        }
                    }
                    self.lines.push(format!(
                        "bench: {:.1} s from the start",
                        self.t0.elapsed().as_secs_f64()
                    ));
                    let text = self.lines.join("\n") + "\n";
                    println!("{text}");
                    if let Err(e) = std::fs::write(&self.out, text) {
                        eprintln!("{}: {e}", self.out.display());
                    }
                    self.phase = Phase::Done;
                    u.bench_running = false;
                } else {
                    self.phase = Phase::Sweep(f + 1);
                }
            }
            Phase::Done => {}
        }
    }

    /// After the frame is built: its shapes counted when the phase asked (not in the frame's times).
    pub fn after_frame(&mut self, ctx: &egui::Context, wave_vertices: usize) {
        if std::mem::take(&mut self.want_count) {
            self.counts = Some(count_shapes(ctx, wave_vertices));
        }
    }
}
