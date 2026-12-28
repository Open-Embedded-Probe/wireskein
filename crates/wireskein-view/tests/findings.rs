//! What the analysis found worth a look, on the screen: a frame around the very lanes and stretch each is on, its words,
//! the list of them among the bus's results, the line of results, the switch, both languages. On an I2C bus recorded as
//! two voltages, made up here with a clock held low, thin pulses and an address nobody answers.

use std::sync::Arc;
use wireskein_view::analog::AnalogLine;
use wireskein_view::command::Command;
use wireskein_view::document::{Document, Source};
use wireskein_view::findings::{self, FindingShape, LAYER};
use wireskein_view::layout::LaneKind;
use wireskein_view::scene::Scene;
use wireskein_view::summary::{Level, Target};
use wireskein_view::{Lang, Session, Tick, Viewport};

/// 10 MHz, a 100 kHz clock: a quarter of its period.
const Q: Tick = 25;

/// The changes of SCL and SDA, both high at first.
#[derive(Default)]
struct Bus {
    t: Tick,
    scl: Vec<Tick>,
    sda: Vec<Tick>,
}

impl Bus {
    fn data(&mut self, v: u8) {
        if self.sda.len() % 2 != usize::from(v == 0) {
            self.sda.push(self.t);
        }
    }
    fn bit(&mut self, v: u8) {
        self.data(v);
        self.scl.extend([self.t + Q, self.t + 3 * Q]);
        self.t += 4 * Q;
    }
    fn byte(&mut self, v: u8, nak: u8) {
        (0..8).rev().for_each(|k| self.bit(v >> k & 1));
        self.bit(nak);
    }
    /// A write to `addr`, the clock held `hold` ticks after it; to nobody: the address alone.
    fn write(&mut self, addr: u8, bytes: &[u8], hold: Tick) {
        self.t += 600;
        self.data(0);
        self.scl.push(self.t + 2 * Q);
        self.t += 3 * Q;
        self.byte(addr << 1, u8::from(bytes.is_empty()));
        self.t += hold;
        bytes.iter().for_each(|b| self.byte(*b, 0));
        self.data(0);
        self.scl.push(self.t + Q);
        self.t += 3 * Q;
        self.data(1);
    }
}

/// The recording of `b`: its two lines as 0 / 3.3 V, a sample a tick.
fn open(b: Bus) -> Session {
    let n = b.t + 1000;
    let volts = |edges: &[Tick]| -> Vec<f32> {
        (0..n)
            .map(|t| {
                if edges.partition_point(|&e| e <= t) % 2 == 0 {
                    3.3
                } else {
                    0.0
                }
            })
            .collect()
    };
    let s = open_volts(n, vec![("SCL", volts(&b.scl)), ("SDA", volts(&b.sda))]);
    assert_eq!(s.analysis().expect("analysed").claims.len(), 1);
    s
}

/// A recording of voltages alone, `n` ticks of a sample each, analysed.
fn open_volts(n: Tick, channels: Vec<(&str, Vec<f32>)>) -> Session {
    let part = wireskein_io::Part {
        part: 0,
        parts: None,
        ticks: n,
        tick0: Some(0),
        meta: Default::default(),
        lines: vec![],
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
    let mut d = Document::from_capture(cap.clone(), "test", Source::Memory(Arc::new(cap)), 0, &[], &[]).unwrap();
    for (name, volts) in channels {
        d.analog.push(AnalogLine::new(name, "V", 0.0, 1.0, volts));
    }
    let mut s = Session::new();
    s.ask_unsaved = false;
    s.open(d);
    s.apply(Command::Resize { width: 1000.0 }).unwrap();
    s.apply(Command::Fit).unwrap();
    while s.step_jobs(1 << 14) {}
    s
}

fn scene(s: &mut Session) -> Scene {
    let view = s.view().id;
    s.scene(view, 7.0).unwrap()
}

/// The lanes a frame is around, by what they are.
fn framed(s: &Session, sc: &Scene, f: &FindingShape) -> Vec<String> {
    let d = s.doc.as_ref().unwrap();
    sc.lanes
        .iter()
        .filter(|l| f.spans.iter().any(|p| l.y >= p.0 && l.y < p.1))
        .map(|l| match &l.lane.kind {
            LaneKind::Digital(i) => d.lines[*i].name.clone(),
            LaneKind::Analog(i) => d.analog[*i].name.clone(),
            LaneKind::Ann { .. } => "read".into(),
            k => format!("{k:?}"),
        })
        .collect()
}

#[test]
fn a_held_clock_is_framed_on_its_voltage_and_the_digital_line_made_of_it() {
    let mut b = Bus::default();
    b.write(0x40, &[0x12, 0x34, 0x5a], 0);
    b.write(0x40, &[0x12, 0x34, 0x5a], 6050);
    let mut s = open(b);
    let sc = scene(&mut s);
    let [f] = &sc.findings[..] else {
        panic!("{:?}", sc.findings)
    };
    assert_eq!(framed(&s, &sc, f), ["SCL", "SCL_d"]);
    // (the two lanes touch: one frame), as wide as the clock was held, its words inside it
    assert_eq!(f.spans.len(), 1);
    let found = &s.analysis().unwrap().findings[0];
    let vp = sc.viewport;
    assert!((f.x0 - vp.x_of(found.s as f64)).abs() < 4.0 && (f.x1 - vp.x_of(found.e as f64)).abs() < 5.0);
    assert_eq!(f.label, "Clock stretch 610 µs");
    assert!(f.x0 < f.at.0 && f.at.0 < f.x1);
    assert_eq!(
        findings::at(&sc.findings, (f.x0 + f.x1) / 2.0, f.spans[0].0 + 1.0),
        Some(f)
    );
    assert_eq!(findings::at(&sc.findings, f.x0 - 5.0, f.spans[0].0 + 1.0), None);

    // the line of results names it, quietly, and leads to it: its row chosen in the list, its frame the one marked
    let line = s.result_line();
    let p = line.problems.last().unwrap();
    assert_eq!((p.level, p.text.as_str()), (Level::Note, "I2C Clock stretch 610 µs"));
    assert_eq!(p.go, Some(Target::Findings { claim: 0 }));
    s.apply(Command::ShowSummaryTarget(p.go.clone().unwrap())).unwrap();
    let c = &s.analysis().unwrap().claims[0];
    let li = c.layers.iter().position(|l| l.name == LAYER).unwrap();
    assert_eq!(li, c.layers.len() - 1);
    assert_eq!(s.lists[0].layer, li);
    let row = c.layers[li].value(0);
    assert_eq!(
        (&row["what"], &row["line"]),
        (&"Clock stretch 610 µs".into(), &"SCL".into())
    );
    let sc = scene(&mut s);
    assert!(sc.findings[0].current && sc.chosen.is_none());
    // it has no row of its own under the bus
    assert!(
        !sc.lanes
            .iter()
            .any(|l| l.lane.kind == LaneKind::Ann { claim: 0, layer: li })
    );

    // in the other language, the list with it
    s.apply(Command::SetLang(Lang::Ja)).unwrap();
    assert_eq!(scene(&mut s).findings[0].label, "クロックストレッチ 610 µs");
    let c = &s.analysis().unwrap().claims[0];
    assert_eq!(c.layers[li].value(0)["what"], "クロックストレッチ 610 µs");

    // turned off and on again
    s.apply(s.command_for("view.findings").unwrap()).unwrap();
    assert!(s.layout.findings_off && scene(&mut s).findings.is_empty());
    s.apply(s.command_for("view.findings").unwrap()).unwrap();
    assert_eq!(scene(&mut s).findings.len(), 1);
    // the bus hidden: nothing of it is framed
    s.apply(Command::HideClaim { claim: 0, hidden: true }).unwrap();
    assert!(scene(&mut s).findings.is_empty());
}

#[test]
fn an_address_nobody_answers_is_framed_on_the_bus_s_rows_and_thin_pulses_seen_whole_are_one() {
    let mut b = Bus::default();
    for k in 0..4 {
        b.write(0x40, &[0x00, k, 0x5a], 0);
    }
    b.write(0x48, &[], 0);
    // two pulses of 3 samples in SDA's zeros of the second write's first byte
    let first = 600 + 3 * Q + 9 * 4 * Q;
    let gap = b.sda.iter().position(|&e| e > first).unwrap();
    for (k, t) in [first + 4 * Q + 2, first + 12 * Q + 2].into_iter().enumerate() {
        b.sda.splice(gap + 2 * k..gap + 2 * k, [t, t + 3]);
    }
    let mut s = open(b);
    let sc = scene(&mut s);
    let of = |sc: &Scene, said: &str| {
        let f = sc.findings.iter().find(|f| f.said.starts_with(said));
        f.unwrap_or_else(|| panic!("no {said}: {:?}", sc.findings)).clone()
    };
    let nobody = of(&sc, "No answer from 0x48");
    assert_eq!(framed(&s, &sc, &nobody), ["read"]);
    // the whole recording in view: the pulses as one frame, on SDA
    let thin = of(&sc, "Thin pulse");
    assert_eq!((thin.count, thin.said.as_str()), (2, "Thin pulse ×2"));
    assert_eq!(framed(&s, &sc, &thin), ["SDA", "SDA_d"]);
    // nearer: each its own, with its width
    s.apply(Command::SetViewport(Viewport::new(first as f64, 0.5, 1000.0)))
        .unwrap();
    let sc = scene(&mut s);
    assert_eq!(sc.findings.len(), 2, "{:?}", sc.findings);
    assert!(
        sc.findings
            .iter()
            .all(|f| f.count == 1 && f.said == "Thin pulse 300 ns")
    );
    // no two of the words lie over each other
    let boxes: Vec<(f32, f32)> = sc
        .findings
        .iter()
        .filter(|f| !f.label.is_empty())
        .map(|f| {
            (
                f.at.0,
                f.at.0 + wireskein_view::paint::text_w(&f.label, findings::TEXT_PX),
            )
        })
        .collect();
    assert_eq!(boxes.len(), 2);
    assert!(boxes[0].1 < boxes[1].0 || boxes[1].1 < boxes[0].0);
    // what the bus's own warning says already is not said twice
    let line = s.result_line();
    let texts: Vec<&str> = line.problems.iter().map(|p| p.text.as_str()).collect();
    assert_eq!(texts.iter().filter(|t| t.contains("0x48")).count(), 1, "{texts:?}");
    assert!(texts.contains(&"I2C Thin pulse ×2"), "{texts:?}");
}

#[test]
fn many_of_a_kind_side_by_side_are_said_once_with_how_many() {
    let mut b = Bus::default();
    (0..3).for_each(|k| b.write(0x40, &[0x00, k], 0));
    // a pulse of 3 samples in every other zero of the first byte
    let first = 600 + 3 * Q + 9 * 4 * Q;
    let gap = b.sda.iter().position(|&e| e > first).unwrap();
    for k in 0..4 {
        let t = first + 8 * k * Q + 4 * Q + 2;
        let at = gap + 2 * k as usize;
        b.sda.splice(at..at, [t, t + 3]);
    }
    let mut s = open(b);
    s.apply(Command::SetViewport(Viewport::new(first as f64 - 100.0, 1.0, 1000.0)))
        .unwrap();
    let sc = scene(&mut s);
    assert_eq!(sc.findings.len(), 4, "{:?}", sc.findings);
    let said: Vec<&str> = sc.findings.iter().map(|f| f.label.as_str()).collect();
    assert_eq!(said, ["Thin pulse ×4", "", "", ""]);
    // the pointer over any of them still says what it is
    assert!(sc.findings.iter().all(|f| f.said == "Thin pulse 300 ns"));
}

#[test]
fn of_a_supply_s_dips_the_deepest_has_its_words_first_and_none_lie_over_a_frame_where_there_is_room() {
    let volts = (0..20_000)
        .map(|t| match t {
            5000..5300 | 7000..7300 => 2.9,
            9000..9600 => 2.4,
            _ => 3.3,
        })
        .collect();
    let mut s = open_volts(20_000, vec![("3V3", volts)]);
    let sc = scene(&mut s);
    let f = &sc.findings;
    assert_eq!(f.len(), 3, "{f:?}");
    assert_eq!(f[2].label, "Supply falls to 2.4 V (from 3.3 V)");
    assert!(f[2].at.0 > f[2].x1);
    // the first's left of it: right of it are the others
    assert_eq!(f[0].label, "Supply falls to 2.9 V (from 3.3 V)");
    assert!(f[0].at.0 < f[0].x0);
}

#[test]
fn a_marker_on_a_channel_is_framed_there_and_kept_in_the_file() {
    let mut b = Bus::default();
    b.write(0x40, &[0x12, 0x34], 600);
    let mut s = open(b);
    s.apply(Command::AddSpanMarker {
        t0: 700,
        t1: 1500,
        name: Some("here".into()),
    })
    .unwrap();
    let id = s.doc.as_ref().unwrap().markers.iter().next().unwrap().id;
    assert!(scene(&mut s).markers[0].spans.is_empty());
    let lines: Vec<String> = s.marker_lines().into_iter().map(|l| l.0).collect();
    assert_eq!(lines, ["SCL", "SDA"]);
    let on = |line: Option<&str>| Command::SetMarkerLine {
        id,
        line: line.map(String::from),
    };
    s.apply(on(Some("SDA"))).unwrap();
    let sc = scene(&mut s);
    let [span] = sc.markers[0].spans[..] else {
        panic!("{:?}", sc.markers)
    };
    let names: Vec<String> = sc
        .lanes
        .iter()
        .filter(|l| l.y >= span.0 && l.y < span.1)
        .map(|l| match &l.lane.kind {
            LaneKind::Analog(i) => s.doc.as_ref().unwrap().analog[*i].name.clone(),
            LaneKind::Digital(i) => s.doc.as_ref().unwrap().lines[*i].name.clone(),
            k => format!("{k:?}"),
        })
        .collect();
    assert_eq!(names, ["SDA", "SDA_d"]);
    // in the file, and back
    let j = s.doc.as_ref().unwrap().markers.get(id).unwrap().to_j(None);
    assert_eq!(j.get("line").s(), Some("SDA"));
    let back = wireskein_view::markers::Marker::from_j(id, &j).unwrap();
    assert!(back.line.as_deref() == Some("SDA") && back.extra.is_empty());
    // a thing found, made a marker: its words, its time, its channel
    let row = wireskein_view::search::ItemRef {
        claim: 0,
        layer: s.analysis().unwrap().claims[0]
            .layers
            .iter()
            .position(|l| l.name == LAYER)
            .unwrap(),
        row: 0,
    };
    s.apply(Command::MarkItem(row)).unwrap();
    let f = &s.analysis().unwrap().findings[0];
    let m = s.doc.as_ref().unwrap().markers.iter().find(|m| m.id != id).unwrap();
    assert_eq!((m.t, m.line.as_deref()), (f.s, Some("SCL")));
    assert!(m.name.starts_with("Clock stretch"), "{}", m.name);
    // a channel not there; every channel again
    assert!(s.apply(on(Some("X"))).is_err());
    s.apply(on(None)).unwrap();
    assert!(scene(&mut s).markers[0].spans.is_empty());
}

#[test]
fn lines_named_the_other_way_about_are_told_by_name() {
    let mut b = Bus::default();
    (0..4).for_each(|k| b.write(0x40, &[0x12, k, 0x5a], 0));
    // (the clock's changes on the line named SDA)
    std::mem::swap(&mut b.scl, &mut b.sda);
    let s = open(b);
    let doc = s.doc.as_ref().unwrap();
    let found = &doc.analysis.as_ref().unwrap().findings;
    let f = found.iter().find(|f| f.kind == "names_crossed").expect("told");
    assert!(f.of_all());
    let said = |lang| f.words(10e6, &s.layout, lang);
    assert_eq!(said(Lang::En), "Not as named: SDA is SCL, SCL is SDA");
    assert_eq!(said(Lang::Ja), "名前と役割が違う: SDA が SCL、SCL が SDA");
}
