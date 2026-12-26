//! The web's core shaken: commands and pointer events in an order nobody thought of, with the work behind them run,
//! left waiting or given back late, and everything the screen shows asked for after each. Nothing may end the core
//! (a panic is the page stopped, or the desktop app gone) and no shape may be drawn at a place that is no number.
//!
//! And what is shown in the end is what is there: each tool asked again for the same, and the recording read again,
//! say the same (a table kept from the lines as they were before is found so). An edit undone leaves everything as it
//! was before it, and done again as it was after; a bus a results list shows, or one hidden, is the same bus in the
//! next reading, whatever its place there.
//!
//! What to press is drawn at random from a seed, so a run is the same every time. A failure is cut down to the few
//! steps that make it, printed as JSON; put into `FOUND` they stay checked. To look further than a test run does:
//! `WSK_SHAKE=1000..1400 cargo test -p wireskein-view-wasm --test shake -- --nocapture`.

use serde_json::{Value, json};
use std::cell::RefCell;
use std::panic::{AssertUnwindSafe, catch_unwind};
use wireskein_view::callouts::CalloutId;
use wireskein_view::chantable::{ChanEdit, Col};
use wireskein_view::command::{Command, Cursor, TableFormat, ViewId};
use wireskein_view::compare::AlignBy;
use wireskein_view::delay::{DelayCmd, EdgeSel};
use wireskein_view::detail::Subject;
use wireskein_view::layout::{BusId, GroupId, Radix, Rgba, RowKey};
use wireskein_view::limits::Quantity;
use wireskein_view::list::ListId;
use wireskein_view::markers::MarkerId;
use wireskein_view::mask::{MaskCmd, Polygon};
use wireskein_view::measure::EdgeKind;
use wireskein_view::pattern::{Edge, Level, PatternCmd};
use wireskein_view::persist::PersistCmd;
use wireskein_view::range::RangeFrom;
use wireskein_view::ribbon::{Bottom, ScreenCmd};
use wireskein_view::search::ItemRef;
use wireskein_view::spectrum::{SpectrumCmd, Window};
use wireskein_view::stats::{MeasureCmd, PeriodCmd, Scope};
use wireskein_view::summary::Target;
use wireskein_view::terminal::{TermId, TermSource};
use wireskein_view::time::TimeBase;
use wireskein_view::xy::XyCmd;
use wireskein_view_wasm::core::{Core, Engine, EngineChange};

/// Steps that once ended the core or left it showing something else than it should: the recording's name, then the
/// steps.
const FOUND: &[(&str, &str)] = &[
    // a list with nothing read in it, written to a file
    (
        "quiet",
        r#"[{"step": 3}, {"cmd": {"ExportTable": {"format": "Csv", "list": 1}}}]"#,
    ),
    // a range narrowed to while the whole recording was being read: the whole one's reading shown over the range's
    (
        "uart",
        r#"[{"cmd": {"Narrow": {"Ticks": [536519, 944645]}}}, {"step": 50}]"#,
    ),
    // a recording cut in place: read by the engine as it was before the cut
    (
        "mixed",
        r#"[{"step": 0}, {"cmd": {"SelectRange": {"t0": 100000, "t1": 300000}}}, {"cmd": "CropToRange"}]"#,
    ),
];

fn data(rel: &str) -> Vec<u8> {
    let p = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../tests/data")
        .join(rel);
    std::fs::read(&p).unwrap_or_else(|e| panic!("{}: {e}", p.display()))
}

/// The recordings: voltages alone, buses of logic, text, parts with a loss between, and one with nothing in it.
const RECORDINGS: [&str; 5] = ["voltages", "mixed", "uart", "parts", "quiet"];

fn recording(name: &str) -> Vec<u8> {
    let made = |cap: &wireskein_io::Capture| {
        let mut out = std::io::Cursor::new(vec![]);
        wireskein_io::write::write_wireskein_to(&mut out, cap, &[]).unwrap();
        out.into_inner()
    };
    let i2c = wireskein_view::synth::i2c_capture(6, 3);
    match name {
        "voltages" => data("analog/i2c_voltages.wireskein"),
        "mixed" => data("examples/mixed-0.wireskein"),
        "uart" => data("rs485_truth/rs485_A_blocks.wireskein"),
        "parts" => {
            let mut cap = i2c;
            let p = cap.parts[0].clone();
            for k in 1..3 {
                let mut q = p.clone();
                q.part = k;
                cap.parts.push(q);
            }
            cap.n_parts = 3;
            cap.layout = "segments".into();
            cap.complete = false;
            cap.lost = vec![json!({"after_part": 1, "reason": "a test", "ticks": 40, "stopped": false})];
            made(&cap)
        }
        _ => {
            let mut cap = i2c;
            for l in &mut cap.parts[0].lines {
                l.edges.clear();
            }
            made(&cap)
        }
    }
}

/// Splitmix64.
struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^ (z >> 31)
    }
    fn below(&mut self, n: usize) -> usize {
        (self.next() % n.max(1) as u64) as usize
    }
    /// True once in `n`.
    fn one_in(&mut self, n: usize) -> bool {
        self.below(n) == 0
    }
    fn unit(&mut self) -> f64 {
        (self.next() >> 11) as f64 / (1u64 << 53) as f64
    }
    fn of<T: Clone>(&mut self, xs: &[T]) -> T {
        xs[self.below(xs.len())].clone()
    }
    fn text(&mut self, xs: &[&str]) -> String {
        self.of(xs).to_string()
    }
}

/// What the commands are about: the names and numbers there are now, and now and then ones there are not.
struct Pool {
    lines: Vec<String>,
    analog: Vec<String>,
    ticks: i64,
    claims: usize,
}

impl Pool {
    fn of(c: &Core) -> Pool {
        let d = c.s.doc.as_ref();
        Pool {
            lines: d.map_or(vec![], |d| d.lines.iter().map(|l| l.name.clone()).collect()),
            analog: d.map_or(vec![], |d| d.analog.iter().map(|l| l.name.clone()).collect()),
            ticks: d.map_or(1000, |d| d.n_ticks),
            claims: c.s.analysis().map_or(0, |a| a.claims.len()),
        }
    }
    fn some(r: &mut Rng, xs: &[String]) -> String {
        if xs.is_empty() || r.one_in(25) {
            r.text(&["", "nope"])
        } else {
            r.of(xs)
        }
    }
    fn line(&self, r: &mut Rng) -> String {
        Self::some(r, &self.lines)
    }
    fn analog(&self, r: &mut Rng) -> String {
        Self::some(r, &self.analog)
    }
    fn any(&self, r: &mut Rng) -> String {
        if r.one_in(2) { self.line(r) } else { self.analog(r) }
    }
    fn maybe(&self, r: &mut Rng, analog: bool) -> Option<String> {
        (!r.one_in(6)).then(|| if analog { self.analog(r) } else { self.line(r) })
    }
    fn keys(&self, r: &mut Rng) -> Vec<String> {
        (0..r.below(4)).map(|_| self.any(r)).collect()
    }
    fn tick(&self, r: &mut Rng) -> i64 {
        match r.below(12) {
            0 => 0,
            1 => self.ticks,
            2 => -1 - r.below(1000) as i64,
            3 => self.ticks + r.below(1000) as i64,
            4 => self.ticks * 4,
            _ => (r.unit() * self.ticks as f64) as i64,
        }
    }
    fn span(&self, r: &mut Rng) -> (i64, i64) {
        let a = self.tick(r);
        let b = if r.one_in(3) {
            a + r.below(50) as i64
        } else {
            self.tick(r)
        };
        (a, b)
    }
    fn claim(&self, r: &mut Rng) -> usize {
        r.below(self.claims + 1)
    }
}

fn scope(r: &mut Rng) -> Scope {
    r.of(&[Scope::View, Scope::Selection, Scope::Whole])
}
fn id(r: &mut Rng) -> u32 {
    r.below(5) as u32
}
fn number(r: &mut Rng) -> String {
    r.text(&[
        "", "0", "1", "1.65", "1..2", "2..1", "-1", "0.3", "10", "1e9", "auto", "half", "10us", "1ms", "1ns..5us", "x",
    ])
}
fn quantity(r: &mut Rng) -> Quantity {
    use Quantity as Q;
    r.of(&[
        Q::Edges,
        Q::Frequency,
        Q::HighShare,
        Q::Period,
        Q::Duty,
        Q::Min,
        Q::Max,
        Q::Rms,
        Q::Rise,
        Q::Overshoot,
        Q::Value,
    ])
}
fn row(r: &mut Rng, p: &Pool) -> RowKey {
    if r.one_in(5) {
        RowKey::Bus(BusId(id(r)))
    } else {
        RowKey::Channel(p.any(r))
    }
}
fn range_from(r: &mut Rng, p: &Pool) -> RangeFrom {
    match r.below(7) {
        0 => RangeFrom::Auto,
        1 => RangeFrom::Selection,
        2 => RangeFrom::View,
        3 => RangeFrom::Marker(MarkerId(id(r))),
        4 => RangeFrom::Between(MarkerId(id(r)), MarkerId(id(r))),
        5 => RangeFrom::Active,
        _ => {
            let (a, b) = p.span(r);
            RangeFrom::Ticks(a, b)
        }
    }
}

/// A command about what is there. Those that need a disk, a device or a server are left out.
fn command(r: &mut Rng, c: &Core) -> Option<Command> {
    use Command as C;
    let p = Pool::of(c);
    let p = &p;
    // half of them by their names, as the palette, the keys and the ribbon give them
    if r.one_in(3) {
        let k = r.of(wireskein_view::command::CATALOGUE).id;
        let cmd = c.s.command_for(k)?;
        let left = matches!(
            cmd,
            C::Capture(_) | C::Reload | C::Quit | C::OpenPath { .. } | C::OpenRun { .. } | C::NewCapture { .. }
        );
        return (!left).then_some(cmd);
    }
    Some(match r.below(74) {
        // lines made of voltages, and math lines: what changes the lines under everything else
        0..=5 => C::SetDerived {
            name: r.one_in(5).then(|| r.text(&["d1", "SCL_d", "TX"])),
            from: p.analog(r),
            threshold: number(r),
        },
        6..=9 => {
            let (a, b) = (p.analog(r), p.analog(r));
            let exprs = [
                format!("{a} - {b}"),
                format!("lowpass({a}, 50000)"),
                format!("{a} * 2"),
                String::new(),
                "1 +".into(),
            ];
            C::SetMath {
                name: (!r.one_in(4)).then(|| r.text(&["M1", "M2"])),
                expr: r.of(&exprs),
            }
        }
        10 => C::SetAnalogProbe {
            key: p.analog(r),
            probe: number(r),
        },
        11 => C::SetAnalogOffset {
            key: p.analog(r),
            offset: number(r),
        },
        12 => C::SetAnalogUnit {
            key: p.analog(r),
            unit: r.text(&["", "A", "mV", "°C"]),
        },
        13 => C::SetAnalogRange {
            key: p.analog(r),
            range: number(r),
        },
        14 => C::ScaleAnalog {
            key: p.analog(r),
            zoom: r.of(&[0.5, 2.0, 1e-6, 1e6, 0.0]),
            at: r.unit(),
            pan: r.of(&[0.0, 0.3, -5.0]),
        },
        15 => C::SetGlitchFilter {
            key: p.line(r),
            width: number(r),
        },
        // the channels
        16 => C::RenameChannel {
            key: p.any(r),
            name: (!r.one_in(3)).then(|| r.text(&["clock", "", "SDA"])),
        },
        17 => C::HideChannel {
            key: p.any(r),
            hidden: r.one_in(2),
        },
        18 => C::OmitHidden(r.one_in(2)),
        19 => C::MoveRow {
            row: row(r, p),
            to: r.below(12),
        },
        20 => C::MoveRowsBefore {
            rows: (0..r.below(4)).map(|_| row(r, p)).collect(),
            before: (!r.one_in(3)).then(|| row(r, p)),
        },
        21 => C::PickChannels { keys: p.keys(r) },
        22 => C::EditChannels {
            keys: p.keys(r),
            edit: match r.below(6) {
                0 => ChanEdit::Shown(r.one_in(2)),
                1 => ChanEdit::Group((!r.one_in(3)).then(|| r.text(&["g", "h"]))),
                2 => ChanEdit::Digitise(number(r)),
                3 => ChanEdit::Height(r.of(&[0.0, 12.0, 400.0])),
                4 => ChanEdit::Glitch(number(r)),
                _ => ChanEdit::Color(Rgba([1, 2, 3, 255])),
            },
        },
        23 => C::SortChannels {
            col: (!r.one_in(3)).then(|| r.of(&[Col::Name, Col::Role, Col::Group, Col::Height, Col::Threshold])),
            desc: r.one_in(2),
        },
        24 => C::FilterChannels(r.text(&["", "S", "zzz"])),
        25 => C::AddGroup {
            name: "g".into(),
            members: p.keys(r),
        },
        26 => C::CollapseGroup {
            id: GroupId(id(r)),
            collapsed: !r.one_in(3),
        },
        27 => C::RemoveGroup(GroupId(id(r))),
        28 => C::AddBus {
            name: "b".into(),
            lines: (0..r.below(4)).map(|_| p.line(r)).collect(),
            radix: r.of(&[Radix::Hex, Radix::Dec, Radix::Bin, Radix::Ascii]),
        },
        29 => C::RemoveBus(BusId(id(r))),
        30 => C::SetLaneScale {
            scale: r.of(&[None, Some(0.2), Some(3.0)]),
        },
        31 => C::GroupClaim(p.claim(r)),
        32 => C::HideClaim {
            claim: p.claim(r),
            hidden: !r.one_in(3),
        },
        33 => C::HideRow {
            claim: p.claim(r),
            row: r.text(&["words:MISO", "bytes", "lines", "I2C", ""]),
            hidden: !r.one_in(3),
        },
        34 => C::SetAnnLayers(r.below(5)),
        // the view, the pointer, the ranges
        35 => {
            let (a, b) = p.span(r);
            C::ShowRange {
                t0: a as f64,
                t1: b as f64,
            }
        }
        36 => C::ZoomAt {
            x: r.of(&[0.0, 300.0, -50.0, 5000.0]),
            factor: r.of(&[0.5, 2.0, 1e-9, 1e9, 0.0]),
        },
        37 => C::Pan {
            px: r.of(&[-10.0, 1e7, -1e7, 300.0]),
        },
        38 => {
            let (t0, t1) = p.span(r);
            C::SelectRange { t0, t1 }
        }
        39 => C::Narrow(range_from(r, p)),
        40 => C::ShowWhole,
        41 => C::SelectFrom(range_from(r, p)),
        42 => C::SetCursor {
            which: r.of(&[Cursor::A, Cursor::B]),
            t: p.tick(r),
        },
        43 => C::SetTimeBase(match r.below(4) {
            0 => TimeBase::Start,
            1 => TimeBase::Shown,
            2 => TimeBase::Trigger,
            _ => TimeBase::Marker(MarkerId(id(r))),
        }),
        44 => C::OpenPart(r.below(4)),
        // markers, callouts
        45 => C::AddMarker {
            t: (!r.one_in(4)).then(|| p.tick(r)),
            name: None,
        },
        46 => {
            let (t0, t1) = p.span(r);
            C::AddSpanMarker { t0, t1, name: None }
        }
        47 => C::RemoveMarker(MarkerId(id(r))),
        48 => C::MoveMarker {
            id: MarkerId(id(r)),
            t: p.tick(r),
        },
        49 => C::SnapMarker {
            id: MarkerId(id(r)),
            line: (!r.one_in(3)).then(|| r.below(5)),
        },
        50 => C::AddCallout {
            t: Some(p.tick(r)),
            line: p.maybe(r, false),
            text: "note".into(),
            range: r.one_in(3).then(|| p.span(r)),
        },
        51 => C::PointCallout {
            id: CalloutId(id(r)),
            t: p.tick(r),
            line: p.maybe(r, false),
        },
        // the tools
        52 => C::Measure(match r.below(8) {
            0 => MeasureCmd::Scope(scope(r)),
            1 => MeasureCmd::Lines(r.one_in(2).then(|| p.keys(r))),
            2 => MeasureCmd::Line {
                name: p.any(r),
                on: r.one_in(2),
            },
            3 => MeasureCmd::LineLevelsText {
                line: p.analog(r),
                text: number(r),
            },
            4 => MeasureCmd::LimitText {
                line: p.any(r),
                quantity: quantity(r),
                min: number(r),
                max: number(r),
            },
            5 => MeasureCmd::ShowFail(r.below(4)),
            6 => MeasureCmd::NextFail,
            _ => MeasureCmd::On(!r.one_in(4)),
        }),
        53 | 54 => C::Periods(match r.below(6) {
            0 => PeriodCmd::Scope(scope(r)),
            1 => PeriodCmd::Bins(r.of(&[0, 1, 40, 5000])),
            2 => PeriodCmd::Show(r.below(9)),
            3 => PeriodCmd::NextOutlier,
            _ => PeriodCmd::Line(p.maybe(r, false)),
        }),
        55 | 56 => C::Delays(match r.below(7) {
            0 => DelayCmd::Scope(scope(r)),
            1 => DelayCmd::LimitText {
                min: number(r),
                max: number(r),
            },
            2 => DelayCmd::Show(r.below(9)),
            3 | 4 => DelayCmd::From {
                line: p.maybe(r, false),
                edge: r.of(&[EdgeSel::Rising, EdgeSel::Any]),
            },
            _ => DelayCmd::To {
                line: p.maybe(r, false),
                edge: r.of(&[EdgeSel::Falling, EdgeSel::Any]),
            },
        }),
        57 => C::Spectrum(match r.below(6) {
            0 => SpectrumCmd::Scope(scope(r)),
            1 => SpectrumCmd::Window(r.of(&[Window::Rect, Window::FlatTop])),
            2 => SpectrumCmd::Segments(r.of(&[0, 1, 7])),
            3 => SpectrumCmd::MarkerAtPeak(r.below(3)),
            4 => SpectrumCmd::Hold(r.one_in(2)),
            _ => SpectrumCmd::Line(p.maybe(r, true)),
        }),
        58 => C::Xy(match r.below(5) {
            0 => XyCmd::X(p.maybe(r, true)),
            1 => XyCmd::Y(p.maybe(r, true)),
            2 => XyCmd::Swap,
            3 => XyCmd::Scope(scope(r)),
            _ => XyCmd::On(true),
        }),
        59 => C::Persist(match r.below(9) {
            0 => PersistCmd::Scope(scope(r)),
            1 => PersistCmd::Periods(r.of(&[0, 1, 9])),
            2 => PersistCmd::LevelText(number(r)),
            3 => PersistCmd::HoldoffText(number(r)),
            4 => PersistCmd::GridFor {
                width: r.of(&[0.0, 300.0]),
                height: r.of(&[0.0, 200.0]),
            },
            5 => PersistCmd::Mask(match r.below(5) {
                0 => MaskCmd::On(true),
                1 => MaskCmd::Keep,
                2 => MaskCmd::AddPolygon(Polygon(vec![[0.1, 0.1], [0.5, 2.0], [0.9, 0.1]])),
                3 => MaskCmd::Next,
                _ => MaskCmd::RemovePolygon(r.below(3)),
            }),
            6 => PersistCmd::On(!r.one_in(4)),
            _ => PersistCmd::Line(p.maybe(r, true)),
        }),
        60 | 61 => C::Pattern(match r.below(7) {
            0 => PatternCmd::Clear,
            1 => PatternCmd::Next,
            2 => PatternCmd::Show(r.below(5)),
            3 => PatternCmd::AddStage,
            4 | 5 => PatternCmd::Term {
                line: p.line(r),
                level: r.of(&[Level::X, Level::High]),
                edge: r.of(&[Edge::Rising, Edge::Any, Edge::None]),
            },
            _ => PatternCmd::Run,
        }),
        // what was read
        62 => C::SelectItem {
            item: ItemRef {
                claim: p.claim(r),
                layer: r.below(4),
                row: r.below(20),
            },
            from: r.one_in(2).then_some(ListId(1)),
        },
        63 => C::ListShow {
            list: ListId(r.below(3) as u32),
            claim: p.claim(r),
            layer: r.below(4),
        },
        64 => match r.below(4) {
            0 => C::ListFilter {
                list: ListId(1),
                query: r.text(&["", "0x50", "error", "bytes>3"]),
            },
            1 => C::ListSort {
                list: ListId(1),
                column: (!r.one_in(3)).then(|| r.text(&["addr", "t", "nope"])),
                desc: r.one_in(2),
            },
            2 => C::ListRadix {
                list: ListId(1),
                radix: r.of(&[None, Some(Radix::Dec), Some(Radix::Ascii)]),
            },
            _ => C::CopyTable { list: ListId(1) },
        },
        65 => C::AddTerminal {
            source: r.one_in(2).then(|| TermSource::Claim(p.claim(r))),
        },
        66 => C::TerminalShow {
            term: TermId(id(r)),
            source: r.one_in(2).then(|| TermSource::Claim(p.claim(r))),
        },
        67 => C::Search(r.text(&["", "0x50", "error", "ack:false", "data>3"])),
        68 => C::Choose(match r.below(5) {
            0 => Subject::Channel(p.any(r)),
            1 => Subject::Bus(p.claim(r)),
            2 => Subject::Marker(MarkerId(id(r))),
            3 => Subject::Range,
            _ => Subject::Recording,
        }),
        69 => C::ShowSummaryTarget(match r.below(3) {
            0 => Target::Bus { claim: p.claim(r) },
            1 => Target::Loss { index: r.below(2) },
            _ => Target::Tick { tick: p.tick(r) },
        }),
        70 => match r.below(6) {
            0 => C::AnalyzeRange {
                range: (!r.one_in(3)).then(|| p.span(r)),
            },
            1 => C::Analyze { hints: json!({}) },
            2 => C::CancelAllJobs,
            3 => C::Decode {
                spec: json!({"buses": [{"protocol": "i2c", "pins": {"scl": p.line(r), "sda": p.line(r)}}]}),
            },
            4 => C::NameByRoles(p.claim(r)),
            _ => C::NextEdge {
                line: (!r.one_in(3)).then(|| r.below(5)),
                kind: EdgeKind::Any,
            },
        },
        71 => match r.below(5) {
            0 => C::CloseReference,
            1 => C::AlignReference(r.of(&[AlignBy::Auto, AlignBy::File, AlignBy::Offset { seconds: 1e-4 }])),
            2 => C::SetReferenceDerived { own: r.one_in(2) },
            3 => C::SetReferenceMath { own: r.one_in(2) },
            _ => C::NextDifference,
        },
        72 => match r.below(5) {
            0 => C::AddView,
            1 => C::CloseView(ViewId(id(r))),
            2 => C::AddList,
            3 => C::CloseList(ListId(id(r))),
            _ => C::ExportTable {
                list: ListId(1),
                format: TableFormat::Csv,
            },
        },
        _ => match r.below(5) {
            0 => C::Screen(ScreenCmd::Fold(false)),
            1 => C::Screen(ScreenCmd::Card(r.one_in(2))),
            2 => C::Screen(ScreenCmd::Bottom(Bottom::Channels)),
            3 => C::Undo,
            _ => C::Redo,
        },
    })
}

/// One step of a run, as JSON: `{"cmd": command}`, `{"step": n}` (that many steps of the work waiting),
/// `{"take": true}` (a job handed out, as the core worker hands an analysis to its engine), `{"give": k}` (the k-th of
/// those handed out given back), `{"pointer": event}`, `{"ref": recording}`, `{"open": recording}`, `{"size": [w, h]}`.
fn next(r: &mut Rng, c: &Core, out: usize) -> Value {
    match r.below(100) {
        0..=9 => json!({"step": r.of(&[1, 3, 50, 100_000])}),
        10..=15 => json!({"take": true}),
        16..=23 if out > 0 => json!({"give": r.below(out)}),
        24..=35 => {
            let k = r.of(&[
                "move", "move", "down", "up", "down", "up", "dbl", "wheel", "leave", "long",
            ]);
            json!({"pointer": {"k": k, "x": r.below(900), "y": r.below(560), "b": r.of(&[0, 0, 0, 2]),
                   "shift": r.one_in(5), "alt": r.one_in(5), "ctrl": r.one_in(6), "dx": 0, "dy": r.of(&[-100, 100]),
                   "t": r.below(100_000)}})
        }
        36 => json!({"size": [r.of(&[20, 300, 900, 2500]), r.of(&[20, 200, 560])]}),
        37 => json!({"ref": r.of(&RECORDINGS)}),
        38 if r.one_in(3) => json!({"open": r.of(&RECORDINGS)}),
        _ => match command(r, c) {
            // ("back": undone and done again at once)
            Some(cmd) if r.one_in(3) => json!({"cmd": cmd, "back": true}),
            Some(cmd) => json!({"cmd": cmd}),
            None => json!({"step": 1}),
        },
    }
}

/// A run: the core, the engine its analyses run in, the jobs handed out.
struct Run {
    core: Core,
    engine: Engine,
    /// everything is done in the core, nothing apart
    here: bool,
    out: Vec<Value>,
    size: (f32, f32),
    /// an analysis was cancelled, or one asked for with hints or a spec of its own: read again it may differ
    read_apart: bool,
}

impl Run {
    fn new(name: &str) -> Run {
        let mut run = Run {
            core: Core::new(),
            engine: Engine::new(),
            here: false,
            out: vec![],
            size: (900.0, 560.0),
            read_apart: false,
        };
        run.open(name);
        run
    }

    fn open(&mut self, name: &str) {
        let b = recording(name);
        let o = self.core.open_bytes(&format!("{name}.wireskein"), b, 0);
        // (what is open may be unsaved: asked about, and let go)
        if self.core.s.confirm().is_some() {
            self.core
                .apply(Command::Unsaved(wireskein_view::session::Answer::Discard));
        } else {
            assert_eq!(o["ok"], true, "{name}: {o}");
        }
    }

    /// A job handed out, as the page's worker does: its engine given the recording open when that is another.
    /// (What was handed out for the one before is given back late: it is for a recording no longer there.)
    fn take(&mut self) -> bool {
        if self.here {
            return false;
        }
        if let EngineChange::Bytes(n, b) = self.core.engine_change() {
            self.engine.set_bytes(&n, b.to_vec());
        }
        let j = self.core.take_remote();
        let there = j.is_some();
        self.out.extend(j);
        there
    }

    fn give(&mut self, k: usize) {
        if self.out.is_empty() {
            return;
        }
        let j = self.out.remove(k % self.out.len());
        let (part, req) = (j["part"].as_u64().unwrap() as usize, j["request"].to_string());
        let doc = match (j["ref"].is_null(), self.core.reference_bytes()) {
            (true, _) => self.engine.run(part, &req),
            (false, Some((name, b))) => {
                let mut e = Engine::new();
                e.set_bytes(&name, b.to_vec());
                e.run(part, &req)
            }
            (false, None) => json!({"error": "gone"}).to_string(),
        };
        let was = Buses::of(&self.core);
        self.core.finish_remote(j["id"].as_u64().unwrap(), &doc);
        was.followed(&self.core);
    }

    /// The edit just made undone (`before`: what was kept before it) and done again.
    fn back(&mut self, before: &[(&'static str, String)]) {
        let after = kept(&self.core);
        for (cmd, want, how) in [
            (Command::Undo, before, "undone"),
            (Command::Redo, &after[..], "done again"),
        ] {
            let what = self.core.s.edits.undo.last().map(|e| e.what);
            let o = self.core.apply(cmd);
            assert_eq!(o["ok"], true, "{what:?} not {how}: {o}");
            for ((k, a), (_, b)) in want.iter().zip(kept(&self.core)) {
                assert!(*a == b, "{how}, another {k}: {a} then {b}");
            }
        }
    }

    fn step(&mut self, v: &Value) {
        if let Some(c) = v.get("cmd") {
            // (as the frontend sends it; refused is fine)
            let c: Command = serde_json::from_value(c.clone()).unwrap_or_else(|e| panic!("{e}: {c}"));
            self.read_apart |= matches!(
                c,
                Command::Analyze { .. } | Command::Decode { .. } | Command::CancelAllJobs | Command::CancelJob(_)
            );
            let was = v.get("back").map(|_| (kept(&self.core), edits(&self.core)));
            let hide = match &c {
                Command::HideClaim { claim, hidden } => Some((*claim, *hidden)),
                _ => None,
            };
            self.core.apply(c);
            // (a bus hidden is hidden, one shown again is shown)
            let s = &self.core.s;
            if let Some((claim, hidden)) = hide
                && (s.doc.as_ref().and_then(|d| d.analysis.as_ref())).is_some_and(|a| claim < a.claims.len())
            {
                assert_eq!(s.layout.hidden_claims.contains(&claim), hidden, "bus {claim}");
            }
            if let Some((before, n)) = was
                && edits(&self.core) > n
            {
                self.back(&before);
            }
        } else if let Some(n) = v["step"].as_u64() {
            let was = Buses::of(&self.core);
            self.core.step(n as usize);
            was.followed(&self.core);
        } else if v.get("take").is_some() {
            self.take();
        } else if let Some(k) = v["give"].as_u64() {
            self.give(k as usize);
        } else if let Some(e) = v.get("pointer") {
            let view = self.core.s.focus.0;
            self.core.pointer(view, &e.to_string());
        } else if let Some(s) = v["size"].as_array() {
            self.size = (s[0].as_f64().unwrap() as f32, s[1].as_f64().unwrap() as f32);
        } else if let Some(n) = v["ref"].as_str() {
            self.core.open_reference_bytes(n, recording(n));
        } else if let Some(n) = v["open"].as_str() {
            self.open(n);
        }
        self.look();
    }

    /// Everything the screen asks for after a change.
    fn look(&mut self) {
        let c = &mut self.core;
        c.automate(0.0);
        while c.take_delivery().is_some() {}
        let views: Vec<u32> = c.s.views.iter().map(|v| v.id.0).collect();
        for v in views {
            let inst = c.frame(v, self.size.0, self.size.1, 6.6, 0.016);
            if let Some(k) = inst.iter().position(|x| !x.is_finite()) {
                panic!("view {v}: a shape at {} (number {k} of {})", inst[k], inst.len());
            }
        }
        let s = c.state();
        assert!(s.is_object());
        for l in s["lists"].as_array().into_iter().flatten() {
            if let Some(id) = l["id"].as_u64() {
                c.list(id as u32, 0, 30);
            }
        }
        for id in 0..4 {
            c.terminal(id, 0, 30);
        }
        c.delay_rows(0, 20);
        c.period_rows(0, 20);
        c.events(0.0);
        for w in wireskein_view::command::CATALOGUE {
            c.s.command_for(w.id);
        }
    }

    /// The work left run to its end, and what is shown then checked.
    fn settle(&mut self) {
        self.finish();
        self.again();
    }

    /// The work left run to its end.
    fn finish(&mut self) {
        for _ in 0..10_000 {
            while self.take() {}
            while !self.out.is_empty() {
                self.give(0);
            }
            if !self.core.step(1000) && !self.core.busy() {
                self.look();
                return;
            }
        }
        panic!("the work never ended");
    }
}

/// How many edits there are to undo.
fn edits(c: &Core) -> usize {
    c.s.edits.undo.len()
}

/// What the edits change, each part in words.
fn kept(c: &Core) -> Vec<(&'static str, String)> {
    let s = &c.s;
    let mut layout = s.layout.clone();
    layout.fit_scale = 0.0;
    let d = s.doc.as_ref();
    vec![
        ("mask", format!("{:?}", s.mask_file())),
        (
            "markers",
            format!("{:?}", d.map(|d| d.markers.iter().collect::<Vec<_>>())),
        ),
        (
            "callouts",
            format!("{:?}", d.map(|d| d.callouts.iter().collect::<Vec<_>>())),
        ),
        ("layout", json!(layout).to_string()),
        ("measures", format!("{:?} {:?}", s.measures.lines, s.measures.setup)),
        ("hints", format!("{:?}", s.hints)),
        (
            "pattern",
            format!("{:?} {:?} {:?}", s.pattern.pattern, s.pattern.stages, s.pattern.scope),
        ),
        ("rules", format!("{:?}", s.auto.rules)),
        (
            "decoding",
            format!("{:?} {:?}", s.manual, d.map(|d| (d.analysis_range, d.shown))),
        ),
        ("keys", format!("{:?}", s.keymap)),
        ("length", format!("{:?}", d.map(|d| d.n_ticks))),
    ]
}

/// A bus in any reading: its protocol, its lines, which of those alike.
type Bus = (String, Vec<String>, usize);

/// The buses of a reading, those hidden, and the one each results list shows.
struct Buses {
    generation: Option<u64>,
    all: Vec<Bus>,
    hidden: Vec<bool>,
    lists: Vec<Option<Bus>>,
}

impl Buses {
    fn of(c: &Core) -> Buses {
        let s = &c.s;
        let mut all: Vec<Bus> = vec![];
        for x in s.analysis().iter().flat_map(|a| &a.claims) {
            let mut lines: Vec<String> = x.roles.iter().map(|r| r.1.clone()).collect();
            lines.sort();
            lines.dedup();
            let nth = all.iter().filter(|b| b.0 == x.protocol && b.1 == lines).count();
            all.push((x.protocol.clone(), lines, nth));
        }
        Buses {
            generation: s.doc.as_ref().map(|d| d.generation),
            hidden: (0..all.len()).map(|i| s.layout.hidden_claims.contains(&i)).collect(),
            lists: s.lists.iter().map(|l| all.get(l.claim).cloned()).collect(),
            all,
        }
    }

    /// Nothing but the reading changed since: the same buses hidden, the same shown.
    fn followed(&self, c: &Core) {
        let now = Buses::of(c);
        if now.generation != self.generation {
            return;
        }
        for (b, hidden) in self.all.iter().zip(&self.hidden) {
            if let Some(j) = now.all.iter().position(|x| x == b) {
                assert!(now.hidden[j] == *hidden, "another bus hidden: {b:?} {hidden} before");
            }
        }
        // (a list may go back to a bus this reading has again)
        for (was, is) in self.lists.iter().zip(&now.lists) {
            if let Some(b) = was
                && now.all.contains(b)
                && is.as_ref() != Some(b)
                && is.as_ref().is_none_or(|x| self.all.contains(x))
            {
                panic!("another bus in a list: {b:?} then {is:?}");
            }
        }
    }
}

/// What the tools say: their views, without the row shown last.
fn tools(c: &Core) -> Vec<(&'static str, Value)> {
    let t = c.state()["tools"].take();
    ["measures", "periods", "delays", "spectrum", "xy", "persist"]
        .into_iter()
        .map(|k| (k, t[k]["view"].clone()))
        .collect()
}

/// Where two values differ first, and how.
fn difference(a: &Value, b: &Value, at: &str) -> Option<String> {
    match (a, b) {
        (Value::Object(x), Value::Object(y)) => x
            .keys()
            .chain(y.keys())
            // (the row or the failure shown last: let go by asking again)
            .filter(|k| !["shown", "cur", "cur_fail"].contains(&k.as_str()))
            .find_map(|k| difference(&a[k], &b[k], &format!("{at}.{k}"))),
        (Value::Array(x), Value::Array(y)) if x.len() == y.len() => x
            .iter()
            .zip(y)
            .enumerate()
            .find_map(|(i, (x, y))| difference(x, y, &format!("{at}[{i}]"))),
        _ => {
            // (a number that came as text, from a reading done apart, may be off in its last digit)
            let close = matches!((a.as_f64(), b.as_f64()), (Some(x), Some(y)) if (x - y).abs() <= x.abs() * 1e-14);
            let short = |v: &Value| v.to_string().chars().take(120).collect::<String>();
            (a != b && !close).then(|| format!("{at}: {} then {}", short(a), short(b)))
        }
    }
}

impl Run {
    /// Asked again, each tool and the analysis say what they said.
    fn again(&mut self) {
        if self.core.s.doc.is_none() {
            return;
        }
        let was = tools(&self.core);
        // each turned to something else and back: worked out anew
        let (on, line, from, edge) = {
            let s = &self.core.s;
            (
                s.measures.on,
                s.periods.line.clone(),
                s.delays.from.clone(),
                s.delays.from_edge,
            )
        };
        let c = &mut self.core;
        c.apply(Command::Measure(MeasureCmd::On(false)));
        c.apply(Command::Measure(MeasureCmd::On(on)));
        c.apply(Command::Periods(PeriodCmd::Line(None)));
        c.apply(Command::Periods(PeriodCmd::Line(line)));
        c.apply(Command::Delays(DelayCmd::From { line: None, edge }));
        c.apply(Command::Delays(DelayCmd::From { line: from, edge }));
        let (segments, periods) = (c.s.spectrum.segments, c.s.persist.periods);
        c.apply(Command::Spectrum(SpectrumCmd::Segments(segments + 1)));
        c.apply(Command::Persist(PersistCmd::Periods(periods + 1)));
        c.apply(Command::Xy(XyCmd::Swap));
        c.state();
        c.apply(Command::Spectrum(SpectrumCmd::Segments(segments)));
        c.apply(Command::Persist(PersistCmd::Periods(periods)));
        c.apply(Command::Xy(XyCmd::Swap));
        self.finish();
        for ((k, a), (_, b)) in was.iter().zip(tools(&self.core)) {
            if let Some(x) = difference(a, &b, k) {
                panic!("asked again, another answer: {x}");
            }
        }
        if self.read_apart {
            return;
        }
        let was = wireskein_view::remote::claims(&self.core.s);
        let range = self.core.s.doc.as_ref().and_then(|d| d.analysis_range);
        // (in the core itself this time: what the engine apart said is of this recording)
        self.here = true;
        self.core.apply(Command::AnalyzeRange { range });
        self.finish();
        self.here = false;
        if let Some(x) = difference(&was, &wireskein_view::remote::claims(&self.core.s), "analysis") {
            panic!("read again, another reading: {x}");
        }
    }
}

thread_local! {
    /// where the last panic was, and what it said
    static SAID: RefCell<String> = const { RefCell::new(String::new()) };
}

/// The steps run on `name`: why they ended the core, if they did.
fn replay(name: &str, steps: &[Value]) -> Option<String> {
    let r = catch_unwind(AssertUnwindSafe(|| {
        let mut run = Run::new(name);
        run.look();
        for s in steps {
            run.step(s);
        }
        run.settle();
    }));
    r.err().map(|_| SAID.with(|s| s.borrow().clone()))
}

/// Seed `seed`'s run of `n` steps: its recording and steps, and why it failed.
fn shake(seed: u64, n: usize) -> Option<(&'static str, Vec<Value>, String)> {
    let mut r = Rng(seed.wrapping_mul(0x1234_5678_9abc_def1));
    let name = RECORDINGS[seed as usize % RECORDINGS.len()];
    let mut steps = vec![];
    let ended = catch_unwind(AssertUnwindSafe(|| {
        let mut run = Run::new(name);
        // (three times in four with its analysis there, as when one looks at a recording before one works on it)
        if !r.one_in(4) {
            run.finish();
            steps.push(json!({"step": 0}));
        }
        for _ in 0..n {
            let s = next(&mut r, &run.core, run.out.len());
            steps.push(s.clone());
            run.step(&s);
        }
        run.settle();
    }));
    ended.err().map(|_| (name, steps, SAID.with(|s| s.borrow().clone())))
}

/// The steps without those the failure does not need.
fn cut_down(name: &str, mut steps: Vec<Value>) -> Vec<Value> {
    let mut size = steps.len() / 2;
    while size > 0 {
        let mut at = 0;
        while at < steps.len() {
            let mut fewer = steps.clone();
            fewer.drain(at..(at + size).min(steps.len()));
            if replay(name, &fewer).is_some() {
                steps = fewer;
            } else {
                at += size;
            }
        }
        size /= 2;
    }
    steps
}

/// What a panic says kept, not printed.
fn quietly() {
    std::panic::set_hook(Box::new(|i| {
        let said = i
            .payload()
            .downcast_ref::<String>()
            .cloned()
            .or(i.payload().downcast_ref::<&str>().map(|s| s.to_string()))
            .unwrap_or_default();
        let at = i
            .location()
            .map(|l| format!("{}:{}", l.file(), l.line()))
            .unwrap_or_default();
        SAID.with(|s| *s.borrow_mut() = format!("{at}: {said}"));
    }));
}

#[test]
fn nothing_pressed_in_any_order_ends_the_core() {
    let (from, to, n) = match std::env::var("WSK_SHAKE") {
        Ok(v) => {
            let (a, b) = v.split_once("..").expect("WSK_SHAKE=FIRST..END");
            (a.parse().unwrap(), b.parse().unwrap(), 80)
        }
        Err(_) => (0, 10, 50),
    };
    quietly();
    let mut told: Vec<String> = vec![];
    for (name, steps) in FOUND {
        let steps: Vec<Value> = serde_json::from_str(steps).unwrap();
        if let Some(why) = replay(name, &steps) {
            told.push(format!("{name}, found before: {why}"));
        }
    }
    let mut seen: Vec<String> = vec![];
    for seed in from..to {
        let Some((name, steps, why)) = shake(seed, n) else {
            continue;
        };
        // (each place once)
        let at: String = match why.split_once("another ") {
            Some((_, what)) => what.split([':', '[']).take(2).collect(),
            None => why.split(": ").next().unwrap_or("").to_string(),
        };
        if seen.contains(&at) {
            continue;
        }
        seen.push(at);
        let few = cut_down(name, steps);
        let few: Vec<String> = few.iter().map(|s| s.to_string()).collect();
        eprintln!("seed {seed}, {name}: {why}\n  [{}]", few.join(",\n   "));
        told.push(format!("seed {seed}, {name}: {why}"));
    }
    let _ = std::panic::take_hook();
    assert!(told.is_empty(), "{} failures:\n{}", told.len(), told.join("\n"));
}
