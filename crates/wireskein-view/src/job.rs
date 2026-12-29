//! Background work (summaries, analyze, decode) as jobs a frontend runs as it can: a step at a time in its frame
//! (the web: no threads forced on wasm), or each on a thread of its own. Either way it polls the progress and can
//! cancel.
//!
//! A [`Job`] is `Send` and carries what it reads (shared, never borrowed from the session). The session queues
//! them; a frontend either calls [`crate::Session::step_jobs`] (the session steps them in place), or takes one
//! ([`crate::Session::take_job`]), calls [`Job::run`] on its own thread and gives it back
//! ([`crate::Session::finish_job`]). The session applies the result when the job comes back, unless the recording
//! it was made for is no longer open. Progress and cancel go through [`JobControl`], shared by the session and the
//! job wherever it runs.
//!
//! A summary job steps a block of a line at a time and its summary is drawn as it grows (the lines' summaries are
//! shared). Analyze and decode are one step each (the engine has no steps of its own yet): on the web they hold the
//! frame they run in.

use crate::Tick;
use crate::analysis::{self, Analysis, Origin};
use crate::digital::{Block, EdgeSource, Lod, LodBuild};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, RwLock};

/// A job's id in the session.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub struct JobId(pub u64);

/// What a job does.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum JobKind {
    Summary,
    Analysis,
    Decode,
    /// a test run's verification (`Command::OpenRun`)
    Verify,
    /// the differences of the main recording and the reference (`compare::DiffWork`)
    Compare,
    /// the measurements table over a range too long to read at once (`stats`)
    Measure,
    /// every period of a line (`stats`)
    Periods,
    /// a pattern searched for on the waveform (`pattern`)
    Pattern,
    /// the delay between two lines (`delay`)
    Delays,
    /// the analysis written as a document, or as annotation rows into the recording (`analysis_export`)
    Export,
}

impl JobKind {
    /// The text key of its name (`text::tr`).
    pub fn text_key(self) -> &'static str {
        match self {
            JobKind::Summary => "job.summary",
            JobKind::Analysis => "job.analysis",
            JobKind::Decode => "job.decode",
            JobKind::Verify => "job.verify",
            JobKind::Compare => "job.compare",
            JobKind::Measure => "job.measure",
            JobKind::Periods => "job.periods",
            JobKind::Pattern => "job.pattern",
            JobKind::Delays => "job.delays",
            JobKind::Export => "job.export",
        }
    }
}

/// Where a job is.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum JobState {
    /// queued in the session
    Pending,
    /// taken by the frontend (on its thread) or being stepped
    Running,
    Done,
    Cancelled,
    Failed(String),
}

/// Progress and cancel, shared by the session and the job wherever it runs.
#[derive(Debug, Default)]
pub struct JobControl {
    cancel: AtomicBool,
    /// f64 bits, 0 to 1
    progress: AtomicU64,
    /// the units of work done and in all, for a job that counts them (a run's verification: its sections; total
    /// 0: none counted)
    done: AtomicU64,
    total: AtomicU64,
}

impl JobControl {
    pub fn cancel(&self) {
        self.cancel.store(true, Ordering::Relaxed);
    }
    pub fn is_cancelled(&self) -> bool {
        self.cancel.load(Ordering::Relaxed)
    }
    pub fn set_progress(&self, f: f64) {
        self.progress.store(f.clamp(0.0, 1.0).to_bits(), Ordering::Relaxed);
    }
    /// How far it is, 0 to 1.
    pub fn progress(&self) -> f64 {
        f64::from_bits(self.progress.load(Ordering::Relaxed))
    }
    /// `done` units of `total` (a job that counts what it does).
    pub fn set_count(&self, done: usize, total: usize) {
        self.done.store(done as u64, Ordering::Relaxed);
        self.total.store(total as u64, Ordering::Relaxed);
    }
    /// The units done and in all, when the job counts them and has some.
    pub fn count(&self) -> Option<(usize, usize)> {
        let total = self.total.load(Ordering::Relaxed) as usize;
        (total > 0).then(|| (self.done.load(Ordering::Relaxed) as usize, total))
    }
}

/// What a finished job gives the session.
pub enum JobOutput {
    /// a line's summary is whole (it was filled in place)
    Summary { line: usize },
    /// the claims of analyze or decode
    Analysis(Analysis),
    /// the differences of the main recording and the reference
    Differences(crate::compare::Differences),
    /// a test run verified (its directory: the run it is for)
    Run {
        dir: String,
        run: Result<crate::run::RunView, String>,
    },
    /// the measurements table over a range
    Measures(crate::stats::MeasureTable),
    /// every period of a line
    Periods(crate::stats::PeriodTable),
    /// the hits of a pattern
    Pattern(crate::pattern::PatternHits),
    /// the delays of one line to another
    Delays(crate::delay::DelayTable),
    /// the analysis written out (`analysis_export::ExportWork`): the document's text, or why it could not be
    Export {
        what: crate::analysis_export::ExportWhat,
        text: Result<String, String>,
    },
}

/// The work of a job: steps until it is done, then its output.
pub trait Work: Send {
    /// One step; false when there is nothing more to do.
    fn step(&mut self, ctl: &JobControl) -> bool;
    /// The output, once the steps are done.
    fn finish(self: Box<Self>) -> JobOutput;
    /// What it does as a value, for a frontend that runs it elsewhere (the web: analyze and decode in a worker of
    /// their own through `Document::job_document`, the result given back with `Session::finish_job_with`); None:
    /// it runs only here.
    fn request(&self) -> Option<Value> {
        None
    }
    /// A block of its work done elsewhere (a summary's level-0 buckets, from `RemoteSummary`) taken in; false once
    /// that was the last. Only a job whose `request` asks for it takes blocks.
    fn feed_block(&mut self, _block: Block) -> Result<bool, String> {
        Err("this job takes no blocks".into())
    }
}

/// A job: its work and what the session knows of it.
pub struct Job {
    pub id: JobId,
    pub kind: JobKind,
    /// what it is about (a line's name, a protocol)
    pub label: String,
    /// the recording it was made for (`Document::generation`)
    pub generation: u64,
    pub ctl: Arc<JobControl>,
    work: Box<dyn Work>,
    done: bool,
}

impl Job {
    pub fn new(kind: JobKind, label: &str, generation: u64, work: Box<dyn Work>) -> Self {
        Job {
            id: JobId(0),
            kind,
            label: label.into(),
            generation,
            ctl: Arc::default(),
            work,
            done: false,
        }
    }
    /// One step; false once it is done or cancelled.
    pub fn step(&mut self) -> bool {
        if self.done || self.ctl.is_cancelled() {
            self.done = true;
            return false;
        }
        let more = self.work.step(&self.ctl);
        if !more {
            self.done = true;
            self.ctl.set_progress(1.0);
        }
        more
    }
    /// Every step (on a thread of the frontend's), until done or cancelled.
    pub fn run(&mut self) {
        while self.step() {}
    }
    pub fn is_done(&self) -> bool {
        self.done
    }
    /// What it does as a value (`Work::request`), when it can run elsewhere.
    pub fn request(&self) -> Option<Value> {
        self.work.request()
    }
    /// A block of its work done elsewhere taken in (`Work::feed_block`), `progress` how far it is (0 to 1); false
    /// once it is done (or cancelled: the blocks after it are not wanted).
    pub fn feed_block(&mut self, block: Block, progress: f64) -> Result<bool, String> {
        if self.done || self.ctl.is_cancelled() {
            self.done = true;
            return Ok(false);
        }
        let more = self.work.feed_block(block)?;
        self.ctl.set_progress(progress);
        if !more {
            self.done = true;
            self.ctl.set_progress(1.0);
        }
        Ok(more)
    }
    /// Its output (None when it was cancelled).
    pub fn output(self) -> Option<JobOutput> {
        if self.ctl.is_cancelled() {
            None
        } else {
            Some(self.work.finish())
        }
    }
}

/// A job as a frontend shows it.
#[derive(Clone, Debug, PartialEq)]
pub struct JobInfo {
    pub id: JobId,
    pub kind: JobKind,
    pub label: String,
    pub state: JobState,
    pub progress: f64,
}

// ---------------------------------------------------------------------------------------------------------------
// the jobs

/// A line's summary built a block a step into the summary the views read.
pub struct SummaryWork {
    pub line: usize,
    src: Arc<dyn EdgeSource>,
    lod: Arc<RwLock<Lod>>,
    build: LodBuild,
    shift0: u32,
    /// stepped here once: no longer handed out (its build would start again from the start)
    started: bool,
}

impl SummaryWork {
    /// The work of a line's summary at level 0 of 2^shift0 ticks a bucket; the shared summary emptied for it.
    pub fn new(line: usize, src: Arc<dyn EdgeSource>, lod: Arc<RwLock<Lod>>, shift0: u32) -> Self {
        let build = LodBuild::new(src.as_ref(), shift0);
        *lod.write().unwrap_or_else(|e| e.into_inner()) = build.empty(src.initial());
        SummaryWork {
            line,
            src,
            lod,
            build,
            shift0,
            started: false,
        }
    }
}

impl Work for SummaryWork {
    fn step(&mut self, ctl: &JobControl) -> bool {
        self.started = true;
        // the block read first, the summary the views read held only while it goes in
        let more = match self.build.read(self.src.as_ref()) {
            Some(b) => b.append_to(&mut self.lod.write().unwrap_or_else(|e| e.into_inner())),
            None => false,
        };
        ctl.set_progress(self.build.fraction());
        more
    }
    fn finish(self: Box<Self>) -> JobOutput {
        JobOutput::Summary { line: self.line }
    }
    /// A line that can be described (`EdgeSource::describe`: a made-up line) before it is stepped here: built
    /// elsewhere by `RemoteSummary`, its blocks given back with `feed_block`.
    fn request(&self) -> Option<Value> {
        if self.started {
            return None;
        }
        let source = self.src.describe()?;
        Some(json!({"summary": {"line": self.line, "shift0": self.shift0, "source": source}}))
    }
    fn feed_block(&mut self, block: Block) -> Result<bool, String> {
        self.started = true;
        Ok(block.append_to(&mut self.lod.write().unwrap_or_else(|e| e.into_inner())))
    }
}

/// A line made again from its description (`EdgeSource::describe`).
pub fn source_from(desc: &Value) -> Result<Box<dyn EdgeSource>, String> {
    if let Some(s) = desc.get("synth") {
        return crate::synth::SynthEdges::from_description(s).map(|l| Box::new(l) as Box<dyn EdgeSource>);
    }
    Err(format!("no line made from {desc}"))
}

/// A summary job's build done elsewhere (a web worker of its own): from the job's request (`{"summary": {"line",
/// "shift0", "source"}}`), its blocks read as `LodBuild` reads them; the job takes them with `Job::feed_block`.
/// The summary is the same as one built in the job.
pub struct RemoteSummary {
    src: Box<dyn EdgeSource>,
    build: LodBuild,
}

impl RemoteSummary {
    pub fn from_request(request: &Value) -> Result<Self, String> {
        let r = request.get("summary").ok_or("not a summary's request")?;
        let shift0 = r.get("shift0").and_then(|v| v.as_u64()).ok_or("no shift0")? as u32;
        let src = source_from(r.get("source").ok_or("no source")?)?;
        let build = LodBuild::new(src.as_ref(), shift0);
        Ok(RemoteSummary { src, build })
    }
    /// The next block (None once the last was read).
    pub fn read(&mut self) -> Option<Block> {
        self.build.read(self.src.as_ref())
    }
    /// How far it has read, 0 to 1.
    pub fn fraction(&self) -> f64 {
        self.build.fraction()
    }
}

/// Changes above which analyze reads a part in pieces (whole, 12.7 million changes took 545 s and 3.5 GB).
pub const SPLIT_ABOVE: u64 = 2_000_000;

/// What analyze and decode read: a part's lines.
#[derive(Clone)]
pub struct PartInput {
    pub lines: Arc<Vec<wireskein_io::Line>>,
    pub tick_hz: f64,
    pub n_ticks: Tick,
    pub part: usize,
    pub meta: Map<String, Value>,
    /// the derived lines at the end of `lines`, on the samples as they are (`derived`): a request run elsewhere
    /// makes them again there
    pub derived: Vec<crate::derived::Derived>,
    /// what their voltages tell beside their bits (`wireskein_analysis::volts`), those in volts
    pub volts: Arc<wireskein_analysis::volts::Volts>,
    /// the analog lines made by an expression (on the samples as they are) that a derived line may be made from: a
    /// request run elsewhere makes them again there
    pub math: Vec<crate::math::Math>,
    /// `lines` cut to these ticks (`document::cut_lines`), None: all of the part
    pub range: Option<(Tick, Tick)>,
}

impl PartInput {
    /// A request (`Work::request`) with what it reads beside the recording's lines: the derived lines and the
    /// range (`Document::job_document` reads them back).
    pub(crate) fn with(&self, mut request: Value) -> Value {
        if !self.derived.is_empty() {
            request["derived"] = json!(self.derived);
            if !self.math.is_empty() {
                request["math"] = json!(self.math);
            }
        }
        if let Some((a, b)) = self.range {
            request["range"] = json!([a, b]);
        }
        request
    }
    pub(crate) fn names(&self) -> Vec<String> {
        self.lines.iter().map(|l| l.name.clone()).collect()
    }
    pub(crate) fn head(&self) -> Map<String, Value> {
        let mut head = Map::new();
        head.insert("part".into(), json!(self.part));
        head.insert("ticks".into(), json!(self.n_ticks));
        head.extend(wireskein_io::wsk::part_keys(&self.meta));
        head
    }
}

/// analyze over a part in memory ("all" mode: every layer of each claim), in pieces when it is long.
pub struct AnalysisWork {
    input: PartInput,
    hints: Value,
    /// the protocol tables written in the app, run after the engine (`crate::drafts`; taken out of the hints)
    tables: Vec<crate::hints::DefinitionFile>,
    /// the marker dialects in use, run after the tables (`crate::drafts::markers_on`; taken out of the hints)
    dialects: Vec<crate::hints::DefinitionFile>,
    /// the marker stream chosen (`crate::drafts::STREAM_KEY`; taken out of the hints)
    stream: Option<crate::drafts::MarkerStream>,
    /// the one segment analysed (`crate::drafts::SEGMENT_KEY`; taken out of the hints)
    segment: Option<String>,
    out: Option<Analysis>,
}

impl AnalysisWork {
    /// hints: analyze's, and the protocol tables to run after it (`drafts::HINTS_KEY`, not given to the engine).
    pub fn new(input: PartInput, mut hints: Value) -> Self {
        let tables = crate::drafts::take_tables(&mut hints);
        let dialects = crate::drafts::take_dialects(&mut hints);
        let stream = crate::drafts::take_stream(&mut hints);
        let segment = crate::drafts::take_segment(&mut hints);
        AnalysisWork {
            input,
            hints,
            tables,
            dialects,
            stream,
            segment,
            out: None,
        }
    }
    /// The analysis document of the part ("all" mode; `analysis::from_document` reads it).
    pub fn document(&self) -> Result<Value, String> {
        let p = &self.input;
        let total: u64 = p.lines.iter().map(|l| l.edges.len() as u64).sum();
        let mut claims: Option<(Vec<Value>, Vec<Value>)> = None;
        let mut lines_owned = None;
        if self.segment.is_some() {
            if total > SPLIT_ABOVE {
                // (as `analyze --segment`, which reads the part whole)
                return Err("a segment of a part read in pieces: choose its range and analyse that".into());
            }
            return self.segment_document();
        }
        if total > SPLIT_ABOVE {
            let mut src = wireskein_io::stream::MemSource::new(&p.lines, p.n_ticks);
            let o = wireskein_analysis::split::Options::default();
            let gf = glitch_filter(&p.meta);
            match wireskein_analysis::split::analyze(
                &mut src,
                p.tick_hz,
                &self.hints,
                &o,
                None,
                &p.head(),
                gf.as_ref(),
                "protocol",
                &p.volts,
            )? {
                wireskein_analysis::split::Split::Pieces(c, _, f, _) => claims = Some((c, f)),
                wireskein_analysis::split::Split::Whole(ls) => lines_owned = Some(ls),
            }
        }
        let (claims, relations, mut findings) = match claims {
            Some((c, f)) => (c, vec![], f),
            None => {
                // as `wireskein analyze --mode all` gives a part read whole: the claims shaped, the relations (a
                // UART pair's SCPI) beside them
                let lines: &[wireskein_io::Line] = lines_owned.as_deref().unwrap_or(&p.lines);
                wireskein_analysis::analyze_found(
                    lines,
                    &p.volts,
                    p.tick_hz,
                    p.n_ticks,
                    &self.hints,
                    &wireskein_analysis::Shape::of("all"),
                )?
            }
        };
        // (moved in, not given to `json!`, which copies what it is given: a long part's claims are most of its memory)
        let mut part = json!({"part": p.part});
        part["claims"] = Value::Array(claims);
        let lines: &[wireskein_io::Line] = lines_owned.as_deref().unwrap_or(&p.lines);
        let claims = part["claims"].as_array().map_or(&[][..], |c| c);
        let does = wireskein_analysis::other_lines::of(
            lines,
            &[],
            None,
            &wireskein_analysis::other_lines::used(claims),
            p.tick_hz,
        );
        wireskein_analysis::findings::of_other_lines(&does, lines, p.tick_hz, &mut findings);
        if !does.is_empty() {
            part["other_lines"] = Value::Array(does);
        }
        if !relations.is_empty() {
            part["relations"] = Value::Array(relations);
        }
        // what is worth a look, as the document has it (docs/analysis-format.md §4.2)
        // (of a range: what its lines' voltages tell is of the whole part)
        let findings: Vec<Value> = findings
            .into_iter()
            .filter(|f| {
                p.range
                    .is_none_or(|(a, b)| f["e"].as_i64().unwrap_or(0) > a && f["s"].as_i64().unwrap_or(0) < b)
            })
            .collect();
        if !findings.is_empty() {
            part["findings"] = Value::Array(findings);
        }
        // its tick rate (`analysis::rate_of`): what a UART's characters and text lines end by
        let mut doc = json!({"rate": p.tick_hz});
        doc["parts"] = Value::Array(vec![part]);
        // the tables written in the app, as `wireskein --definitions DIR analyze` runs a directory's after its engine
        if !self.tables.is_empty() {
            let pr = crate::drafts::provider();
            crate::drafts::run_on(&mut doc, &self.tables, p.tick_hz, pr.as_deref());
        }
        // the marker dialects: the marker stream's segments on its UART bus (not in what is written out)
        crate::drafts::markers_with(&mut doc, &self.dialects, self.stream.as_ref(), p.tick_hz, p.n_ticks);
        Ok(doc)
    }

    /// The document of one segment (`analyze --segment PATH`): the part analysed whole (the buses found on all of
    /// it, the tables and dialects run on it), then its claims made again over the segment's ticks
    /// (`drafts::segment_on`).
    fn segment_document(&self) -> Result<Value, String> {
        let p = &self.input;
        let chans: Vec<wireskein_core::Channel> = p
            .lines
            .iter()
            .map(|l| wireskein_core::Channel::new(&l.name, l.initial, &l.edges))
            .collect();
        let view = wireskein_core::View::new(p.tick_hz, p.n_ticks, chans)?;
        let (claims, relations) = wireskein_core::analyze_full(&view, &self.hints);
        let shape = wireskein_analysis::Shape::of("all");
        let docs = wireskein_analysis::claims_shaped(&claims, &shape, &p.lines, p.tick_hz, p.n_ticks, None);
        let mut part = json!({"part": p.part});
        part["claims"] = Value::Array(docs);
        if !relations.is_empty() {
            part["relations"] = Value::Array(relations);
        }
        // its tick rate (`analysis::rate_of`): what a UART's characters and text lines end by
        let mut doc = json!({"rate": p.tick_hz});
        doc["parts"] = Value::Array(vec![part]);
        if !self.tables.is_empty() {
            let pr = crate::drafts::provider();
            crate::drafts::run_on(&mut doc, &self.tables, p.tick_hz, pr.as_deref());
        }
        let found = crate::drafts::markers_with(
            &mut doc,
            &self.dialects,
            Some(&self.stream.clone().unwrap_or_default()),
            p.tick_hz,
            p.n_ticks,
        );
        let windowed =
            |w: (i64, i64)| wireskein_analysis::claims_shaped(&claims, &shape, &p.lines, p.tick_hz, p.n_ticks, Some(w));
        crate::drafts::segment_on(
            &mut doc,
            found.as_ref(),
            self.segment.as_deref().unwrap_or(""),
            &windowed,
            p.n_ticks,
        )?;
        Ok(doc)
    }
}

impl Work for AnalysisWork {
    fn step(&mut self, _ctl: &JobControl) -> bool {
        let names = self.input.names();
        self.out = Some(output_of(
            &json!({"analyze": {}}),
            self.document(),
            self.input.part,
            &names,
        ));
        false
    }
    fn request(&self) -> Option<Value> {
        let mut hints = self.hints.clone();
        if !self.tables.is_empty()
            && let Some(m) = hints.as_object_mut()
        {
            m.insert(crate::drafts::HINTS_KEY.into(), json!(self.tables));
        }
        if !self.dialects.is_empty()
            && let Some(m) = hints.as_object_mut()
        {
            m.insert(crate::drafts::DIALECTS_KEY.into(), json!(self.dialects));
        }
        if let (Some(st), Some(m)) = (&self.stream, hints.as_object_mut()) {
            m.insert(crate::drafts::STREAM_KEY.into(), json!(st));
        }
        if let (Some(sg), Some(m)) = (&self.segment, hints.as_object_mut()) {
            m.insert(crate::drafts::SEGMENT_KEY.into(), json!(sg));
        }
        Some(self.input.with(json!({"analyze": hints})))
    }
    fn finish(self: Box<Self>) -> JobOutput {
        JobOutput::Analysis(
            self.out
                .unwrap_or_else(|| Analysis::failed(Origin::Analyze, "not run".into())),
        )
    }
}

/// decode of a part in memory with a spec's buses (the manual way: lines, protocol and settings chosen), and the
/// automatic analysis of the lines they leave when it is given that one's hints.
pub struct DecodeWork {
    input: PartInput,
    spec: Value,
    rest: Option<Value>,
    out: Option<Analysis>,
}

impl DecodeWork {
    /// spec: {"buses": [{"protocol", "pins": {role: line}, "params"?}], "depth"?} (docs/analysis-format.md §2).
    /// rest: the hints the lines of no bus of the spec are analysed with; None: they are not read.
    pub fn new(input: PartInput, spec: Value, rest: Option<Value>) -> Self {
        DecodeWork {
            input,
            spec,
            rest,
            out: None,
        }
    }
    /// The analysis document of the lines of no bus of the spec (None: not asked for, or there are none).
    fn rest_document(&self) -> Option<Result<Value, String>> {
        let hints = self.rest.clone()?;
        let named: Vec<&str> = (self.spec["buses"].as_array().into_iter().flatten())
            .filter_map(|b| b["pins"].as_object())
            .flat_map(|p| p.values().filter_map(Value::as_str))
            .collect();
        let of = |l: &&wireskein_io::Line| !named.contains(&l.name.as_str());
        let lines: Vec<wireskein_io::Line> = self.input.lines.iter().filter(of).cloned().collect();
        if lines.is_empty() {
            return None;
        }
        let mut input = self.input.clone();
        input.lines = Arc::new(lines);
        Some(AnalysisWork::new(input, hints).document())
    }
}

impl DecodeWork {
    /// The decode document of the part (`decode::part`'s; `analysis::from_decode` reads it), the analysis document of
    /// the other lines in it as `rest`.
    pub fn document(&self) -> Result<Value, String> {
        let p = &self.input;
        let spec = wireskein_analysis::decode::Spec::of(&self.spec)?;
        let gf = glitch_filter(&p.meta);
        // (the other lines are read apart, or not at all)
        let alone = self.rest.is_some();
        let mut m =
            wireskein_analysis::decode::part(&p.lines, p.tick_hz, p.n_ticks, &spec, &p.head(), alone, gf.as_ref())?;
        // its tick rate (`analysis::rate_of`): what a UART's characters and text lines end by
        m.entry("rate").or_insert(json!(p.tick_hz));
        if let Some(rest) = self.rest_document() {
            m.insert("rest".into(), rest?);
        }
        Ok(Value::Object(m))
    }
}

impl Work for DecodeWork {
    fn step(&mut self, _ctl: &JobControl) -> bool {
        let names = self.input.names();
        self.out = Some(output_of(
            &json!({"decode": {}}),
            self.document(),
            self.input.part,
            &names,
        ));
        false
    }
    fn request(&self) -> Option<Value> {
        let mut r = json!({"decode": self.spec});
        if let Some(h) = &self.rest {
            r["rest"] = h.clone();
        }
        Some(self.input.with(r))
    }
    fn finish(self: Box<Self>) -> JobOutput {
        JobOutput::Analysis(
            self.out
                .unwrap_or_else(|| Analysis::failed(Origin::Decode, "not run".into())),
        )
    }
}

/// The analysis of a request's document (`Work::request`: {"analyze": hints} or {"decode": spec}; the document
/// made by `AnalysisWork::document` / `DecodeWork::document`, here or elsewhere) for part `part` of these lines.
pub fn output_of(request: &Value, doc: Result<Value, String>, part: usize, line_names: &[String]) -> Analysis {
    let decode = request.get("decode").is_some();
    let mut a = match (doc, decode) {
        (Ok(d), false) => analysis::from_document(d, part, line_names),
        (Ok(d), true) => analysis::from_decode(d, line_names),
        (Err(e), false) => Analysis::failed(Origin::Analyze, e),
        (Err(e), true) => Analysis::failed(Origin::Decode, e),
    };
    a.name_made(&crate::derived::of_request(request));
    a
}

/// The output of any request run elsewhere (`output_of`'s analyses, and an export's text: {"export": ...}, its
/// document a JSON string).
pub fn output_for(request: &Value, doc: Result<Value, String>, part: usize, line_names: &[String]) -> JobOutput {
    if let Some(x) = request.get("export") {
        let what = serde_json::from_value(x["what"].clone()).unwrap_or(crate::analysis_export::ExportWhat::Analysis);
        let text = doc.and_then(|d| match d {
            Value::String(s) => Ok(s),
            _ => Err("an export gave no text".to_string()),
        });
        return JobOutput::Export { what, text };
    }
    JobOutput::Analysis(output_of(request, doc, part, line_names))
}

/// The probe's glitch filter a part was taken with, if any.
pub fn glitch_filter_of(meta: &Map<String, Value>) -> Option<Value> {
    glitch_filter(meta)
}

/// The probe's glitch filter a part was taken with (as wireskein-analysis's decode reads it from the meta).
fn glitch_filter(meta: &Map<String, Value>) -> Option<Value> {
    meta.get("probe")
        .and_then(|p| p.get("glitch_filter_ns"))
        .filter(|v| wireskein_analysis::nonempty(v) && **v != json!(0) && **v != json!(false))
        .cloned()
}

/// Made-up transactions over a made-up recording (the list and the annotations measured without an engine), made
/// `SYNTH_STEP` at a time: a step stays short where the session steps it between frames (the web's core worker;
/// 500 000 made at once held it 0.9 s).
pub struct SynthAnalysisWork {
    build: Option<crate::synth::FakeAnalysis>,
    out: Option<Analysis>,
}

/// The made-up transactions a step makes (about 1 ms natively; 2048 held the web's core worker 20 to 30 ms).
pub const SYNTH_STEP: usize = 512;

impl SynthAnalysisWork {
    pub fn new(n_items: usize, n_ticks: Tick, anchor: Option<&str>) -> Self {
        SynthAnalysisWork {
            build: Some(crate::synth::FakeAnalysis::new(n_items, n_ticks, anchor)),
            out: None,
        }
    }
}

impl Work for SynthAnalysisWork {
    fn step(&mut self, ctl: &JobControl) -> bool {
        let Some(b) = self.build.as_mut() else { return false };
        let more = b.step(SYNTH_STEP);
        ctl.set_progress(b.fraction());
        if !more && let Some(b) = self.build.take() {
            self.out = Some(b.finish());
        }
        more
    }
    fn finish(self: Box<Self>) -> JobOutput {
        JobOutput::Analysis(
            self.out
                .unwrap_or_else(|| Analysis::failed(Origin::Synth, "not run".into())),
        )
    }
}

/// The differences of the main recording and the reference (`compare::DiffWork`), a block of changes a step.
pub struct CompareWork(Option<crate::compare::DiffWork>, Option<crate::compare::Differences>);

impl CompareWork {
    /// The job of it, for the main recording's generation (its result dropped when another is open).
    pub fn job(main: &crate::document::Document, r: &crate::compare::Reference, tolerance_s: Option<f64>) -> Job {
        let pairs = crate::compare::pairs_by_name(main, &r.doc);
        CompareWork::job_paired(main, r, tolerance_s, &pairs)
    }
    /// The same with the lines paired as given (`compare::DiffWork::paired`).
    pub fn job_paired(
        main: &crate::document::Document,
        r: &crate::compare::Reference,
        tolerance_s: Option<f64>,
        pairs: &[(usize, usize)],
    ) -> Job {
        let w = crate::compare::DiffWork::paired(main, r, tolerance_s, pairs);
        Job::new(
            JobKind::Compare,
            &r.doc.title,
            main.generation,
            Box::new(CompareWork(Some(w), None)),
        )
    }
}

impl Work for CompareWork {
    fn step(&mut self, ctl: &JobControl) -> bool {
        let Some(w) = self.0.as_mut() else { return false };
        if w.step(crate::compare::DIFF_STEP_EDGES) {
            ctl.set_progress(w.fraction());
            return true;
        }
        self.1 = self.0.take().map(|w| w.finish());
        false
    }
    fn finish(self: Box<Self>) -> JobOutput {
        JobOutput::Differences(self.1.unwrap_or_default())
    }
}

/// A test run's verification (feature `native`): every expectation judged on its captures, then its sections
/// placed; two steps, each going a section at a time inside (`wireskein_verify::verify_with`, `sections_with`): the
/// progress moves with each section judged (to `JUDGED`) and each segment placed (to 1), the sections judged are
/// counted (`JobControl::count`), and a cancel stops it at the next section. Not tied to a recording: the run's
/// captures may be opened in turn while it runs, and its result goes to the run open when it comes back
/// (`Session::finish_job`).
#[cfg(feature = "native")]
pub struct VerifyWork {
    dir: std::path::PathBuf,
    /// what the checks of a protocol of one's own read by (`Session::protocol_tables`)
    tables: Vec<crate::hints::DefinitionFile>,
    results: Option<(Vec<crate::run::RunResult>, String)>,
    out: Option<Result<crate::run::RunView, String>>,
}

/// The progress of a run's verification when its expectations are judged (placing the sections, which reads the
/// captures again for every segment, the rest).
#[cfg(feature = "native")]
pub const JUDGED: f64 = 0.75;

#[cfg(feature = "native")]
impl VerifyWork {
    /// The verification of the run in `dir` (its directory or its run.json).
    pub fn new(dir: &std::path::Path) -> Self {
        VerifyWork {
            dir: crate::run::run_dir(dir).to_path_buf(),
            tables: vec![],
            results: None,
            out: None,
        }
    }
    /// The job of it (its label the run's directory).
    pub fn job(dir: &std::path::Path) -> Job {
        VerifyWork::job_with(dir, vec![])
    }
    /// The same with the protocol tables in use (`Session::protocol_tables`).
    pub fn job_with(dir: &std::path::Path, tables: Vec<crate::hints::DefinitionFile>) -> Job {
        let mut w = VerifyWork::new(dir);
        w.tables = tables;
        let label = w.dir.to_string_lossy().to_string();
        Job::new(JobKind::Verify, &label, 0, Box::new(w))
    }
}

#[cfg(feature = "native")]
impl Work for VerifyWork {
    fn step(&mut self, ctl: &JobControl) -> bool {
        if self.out.is_some() {
            return false;
        }
        if self.results.is_none() {
            let tables = self.tables.iter().map(|t| serde_json::json!(t)).collect();
            wireskein_verify::decoded::set_protocol_tables(tables);
        }
        match self.results.take() {
            None => match crate::run::verify_results_with(&self.dir, |done, total| {
                ctl.set_count(done, total);
                if total > 0 {
                    ctl.set_progress(JUDGED * done as f64 / total as f64);
                }
                !ctl.is_cancelled()
            }) {
                Ok(r) => {
                    self.results = Some(r);
                    ctl.set_progress(JUDGED);
                    true
                }
                Err(e) => {
                    self.out = Some(Err(e));
                    false
                }
            },
            Some((results, summary)) => {
                let placed = crate::run::place_sections_with(&self.dir, &results, |done, total| {
                    if total > 0 {
                        ctl.set_progress(JUDGED + (1.0 - JUDGED) * done as f64 / total as f64);
                    }
                    !ctl.is_cancelled()
                });
                self.out = Some(placed.and_then(|sections| {
                    let mut r = crate::run::RunView::read(&self.dir)?;
                    r.results = results;
                    r.sections = sections;
                    r.summary = summary;
                    r.verified = true;
                    Ok(r)
                }));
                false
            }
        }
    }
    fn finish(self: Box<Self>) -> JobOutput {
        let dir = self.dir.to_string_lossy().to_string();
        JobOutput::Run {
            dir,
            run: self.out.unwrap_or_else(|| Err("not run".into())),
        }
    }
}
