//! The tools' tables written out (CSV / JSON, and through the automation API), their findings as bands on the
//! waveform, and a bus's value in the pattern search and the measurements' limits; each checked against values
//! counted by hand or a plain loop over the same changes.

use serde_json::{Value, json};
use std::sync::Arc;
use wireskein_view::bands::BandKind;
use wireskein_view::busval::{BusCond, BusSource, Resolved, ValueCmp};
use wireskein_view::command::{Command, TableFormat};
use wireskein_view::delay::{DelayCmd, EdgeSel};
use wireskein_view::document::{Document, Source};
use wireskein_view::layout::Radix;
use wireskein_view::limits::{Limit, Quantity};
use wireskein_view::pattern::{Edge, Level, Pattern, PatternCmd, Term};
use wireskein_view::remote::{self, Request};
use wireskein_view::stats::{MeasureCmd, PeriodCmd, Scope};
use wireskein_view::tables::ToolTable;
use wireskein_view::{Outcome, Session, Tick};

fn line(name: &str, initial: u8, edges: Vec<Tick>) -> wireskein_io::Line {
    wireskein_io::Line {
        name: name.into(),
        initial,
        edges,
        step: 1,
        phase: 0,
        reduction: None,
        acquisition: Default::default(),
    }
}

/// A recording at 1 MHz (a tick a µs).
fn capture(ticks: Tick, lines: Vec<wireskein_io::Line>) -> wireskein_io::Capture {
    let part = wireskein_io::Part {
        part: 0,
        parts: None,
        ticks,
        tick0: Some(0),
        meta: Default::default(),
        lines,
        events: vec![],
        analog: vec![],
        skipped: vec![],
    };
    wireskein_io::Capture {
        kind: wireskein_io::Kind::WireSkein,
        tick_hz: (1_000_000, 1),
        id: None,
        complete: true,
        lost: vec![],
        layout: "timeline".into(),
        n_parts: 1,
        meta: Default::default(),
        parts: vec![part],
    }
}

fn open(cap: wireskein_io::Capture) -> Session {
    let mut s = Session::new();
    let d = Document::from_capture(cap.clone(), "test", Source::Memory(Arc::new(cap)), 0, &[], &[]).unwrap();
    s.open(d);
    s.apply(Command::Resize { width: 1000.0 }).unwrap();
    s.apply(Command::Fit).unwrap();
    run_jobs(&mut s);
    s
}

fn run_jobs(s: &mut Session) {
    while s.step_jobs(1 << 12) {}
}

/// clk: a period of 20 ticks over 10,000; g: pulses 3000–3100, a 2-tick glitch at 5000, 7000–7400.
fn clock_and_glitch() -> wireskein_io::Capture {
    let clk: Vec<Tick> = (1..1000).map(|k| k * 10).collect();
    let g = vec![3000, 3100, 5000, 5002, 7000, 7400];
    capture(10_000, vec![line("clk", 0, clk), line("g", 0, g)])
}

/// A 3-bit counter d2 d1 d0 (a step every 10 ticks, 0 to 7 over and over) and a clock rising 5 ticks into each step.
fn counter() -> wireskein_io::Capture {
    let n = 1000;
    let mut bits: [Vec<Tick>; 3] = Default::default();
    for k in 1..n {
        let (a, b) = ((k - 1) % 8, k % 8);
        for (i, e) in bits.iter_mut().enumerate() {
            if (a >> i) & 1 != (b >> i) & 1 {
                e.push(k * 10);
            }
        }
    }
    let clk: Vec<Tick> = (0..n).flat_map(|k| [k * 10 + 5, k * 10 + 8]).collect();
    let [d0, d1, d2] = bits;
    capture(
        n * 10,
        vec![
            line("d2", 0, d2),
            line("d1", 0, d1),
            line("d0", 0, d0),
            line("clk", 0, clk),
        ],
    )
}

/// UART at 100 ticks a bit (10 kBd at 1 MHz), 8N1, idle high: the bytes at their start ticks.
fn uart(name: &str, msgs: &[(Tick, &[u8])]) -> wireskein_io::Line {
    let mut edges = vec![];
    let mut level = 1u8;
    let mut put = |t: Tick, v: u8, edges: &mut Vec<Tick>| {
        if v != level {
            edges.push(t);
            level = v;
        }
    };
    for &(t0, bytes) in msgs {
        for (k, &b) in bytes.iter().enumerate() {
            let t = t0 + k as Tick * 1000;
            put(t, 0, &mut edges);
            for i in 0..8 {
                put(t + 100 * (i + 1), (b >> i) & 1, &mut edges);
            }
            put(t + 900, 1, &mut edges);
        }
    }
    line(name, 1, edges)
}

/// A UART pair: questions on TX, answers on RX.
fn uart_pair() -> wireskein_io::Capture {
    let (mut tx, mut rx) = (vec![], vec![]);
    let mut t: Tick = 1000;
    for _ in 0..24 {
        tx.push((t, &b"*IDN?\n"[..]));
        t += 6 * 1000 + 5000;
        rx.push((t, &b"ACME Instruments Model One\n"[..]));
        t += 27 * 1000 + 20_000;
    }
    capture(t + 10_000, vec![uart("TX", &tx), uart("RX", &rx)])
}

fn text_of(o: Outcome) -> (String, String) {
    match o {
        Outcome::Text { name, text, .. } => (name, text),
        o => panic!("{o:?}"),
    }
}

fn export(s: &mut Session, table: ToolTable, format: TableFormat) -> (String, String) {
    text_of(s.apply(Command::ExportTool { table, format }).unwrap())
}

fn csv_rows(text: &str) -> Vec<Vec<String>> {
    text.lines()
        .map(|l| l.split(',').map(str::to_string).collect())
        .collect()
}

fn get(s: &mut Session, path: &str, query: &str) -> (u16, Value) {
    let r = remote::handle(
        s,
        &Request {
            method: "GET",
            path,
            query,
            body: b"",
        },
    );
    (r.status, r.body)
}

#[test]
fn every_table_written_out() {
    let mut s = open(clock_and_glitch());
    // the measurements, worked out at once without the panel; then with a limit that the glitch fails
    let (name, text) = export(&mut s, ToolTable::Measures, TableFormat::Csv);
    assert_eq!(name, "test-measurements.csv");
    let rows = csv_rows(&text);
    assert_eq!(
        rows[0].join(","),
        "line,kind,quantity,unit,value,n,min,mean,max,sd,limit_min,limit_max,checked,failed,verdict"
    );
    let period = rows.iter().find(|r| r[0] == "clk" && r[2] == "period").unwrap();
    assert_eq!((period[3].as_str(), period[7].as_str()), ("s", "0.00002"));
    s.apply(Command::Measure(MeasureCmd::On(true))).unwrap();
    s.apply(Command::Measure(MeasureCmd::Scope(Scope::Whole))).unwrap();
    s.apply(Command::Measure(MeasureCmd::LimitText {
        line: "g".into(),
        quantity: Quantity::High,
        min: "10us".into(),
        max: "".into(),
    }))
    .unwrap();
    run_jobs(&mut s);
    let (_, text) = export(&mut s, ToolTable::Measures, TableFormat::Csv);
    let rows = csv_rows(&text);
    let high = rows.iter().find(|r| r[0] == "g" && r[2] == "high").unwrap();
    assert_eq!(
        (
            high[10].as_str(),
            high[12].as_str(),
            high[13].as_str(),
            high[14].as_str()
        ),
        ("0.00001", "3", "1", "fail")
    );
    let freq = rows.iter().find(|r| r[0] == "clk" && r[2] == "frequency").unwrap();
    assert_eq!(
        (freq[3].as_str(), freq[4].as_str(), freq[14].as_str()),
        ("Hz", "50000", "")
    );
    // the failures: the glitch at 5000
    let (_, text) = export(&mut s, ToolTable::LimitFails, TableFormat::Csv);
    let rows = csv_rows(&text);
    assert_eq!(rows.len(), 2);
    assert_eq!(rows[1][1..4].join(","), "g,high,0.000002");
    assert_eq!((rows[1][7].as_str(), rows[1][9].as_str()), ("5000", "5002"));
    // every period of clk: 499 whole cycles of 20 ticks
    s.apply(Command::Periods(PeriodCmd::Line(Some("clk".into())))).unwrap();
    run_jobs(&mut s);
    let (_, text) = export(&mut s, ToolTable::Periods, TableFormat::Csv);
    let rows = csv_rows(&text);
    assert_eq!(rows.len(), 1 + 499);
    assert_eq!(rows[1][1..6].join(","), "0.00001,0.00002,0.00001,0.00001,0.5");
    // the delays of g's edges to clk's next rising edge, as JSON
    s.apply(Command::Delays(DelayCmd::From {
        line: Some("g".into()),
        edge: EdgeSel::Any,
    }))
    .unwrap();
    s.apply(Command::Delays(DelayCmd::To {
        line: Some("clk".into()),
        edge: EdgeSel::Rising,
    }))
    .unwrap();
    run_jobs(&mut s);
    let (name, text) = export(&mut s, ToolTable::Delays, TableFormat::Json);
    assert!(name.ends_with("-delays.json"));
    let j: Value = serde_json::from_str(&text).unwrap();
    assert_eq!(j["table"], json!("delays"));
    let rows = j["rows"].as_array().unwrap();
    assert_eq!(rows.len(), s.delays.table.as_ref().unwrap().rows.len());
    // g rises at 3000 where clk falls: its next rising edge is at 3010
    assert_eq!(
        (rows[0]["from"].clone(), rows[0]["to"].clone()),
        (json!(3000), json!(3010))
    );
    assert!((rows[0]["delay_s"].as_f64().unwrap() - 10e-6).abs() < 1e-15);
    // the pattern's hits: g's rising edges
    s.apply(Command::Pattern(PatternCmd::Term {
        line: "g".into(),
        level: Level::X,
        edge: Edge::Rising,
    }))
    .unwrap();
    assert!(
        s.apply(Command::ExportTool {
            table: ToolTable::PatternHits,
            format: TableFormat::Csv
        })
        .is_err()
    );
    s.apply(Command::Pattern(PatternCmd::Run)).unwrap();
    run_jobs(&mut s);
    let (_, text) = export(&mut s, ToolTable::PatternHits, TableFormat::Csv);
    let rows = csv_rows(&text);
    assert_eq!(rows.len(), 1 + 3);
    assert_eq!(rows[2][5], "5000");
    // through the automation API, and the catalogue's ids
    let (code, r) = get(&mut s, "/api/export", "table=limit_fails");
    assert_eq!((code, r["name"].clone()), (200, json!("test-limit-failures.csv")));
    assert!(r["text"].as_str().unwrap().starts_with("index,line,quantity"));
    let (code, r) = get(&mut s, "/api/export", "table=pattern&format=json");
    assert_eq!(code, 200);
    assert_eq!(
        serde_json::from_str::<Value>(r["text"].as_str().unwrap()).unwrap()["rows"][1]["at"],
        json!(5000)
    );
    assert_eq!(get(&mut s, "/api/export", "table=nope").0, 400);
    assert_eq!(get(&mut s, "/api/export", "table=terminal").0, 400);
    assert_eq!(
        s.command_for("periods.export_csv"),
        Some(Command::ExportTool {
            table: ToolTable::Periods,
            format: TableFormat::Csv
        })
    );
}

#[test]
fn a_terminal_written_out() {
    let mut s = open(uart_pair());
    s.apply(Command::AddTerminal { source: None }).unwrap();
    let id = s.terminals[0].id;
    let (_, text) = export(&mut s, ToolTable::Terminal(id), TableFormat::Csv);
    let rows = csv_rows(&text);
    assert_eq!(
        rows[0].join(","),
        "index,start_s,end_s,side,error,complete,text,start,end"
    );
    assert!(rows.len() > 24, "{}", rows.len());
    assert!(text.contains("*IDN?") || text.contains("ACME"), "{text}");
}

#[test]
fn findings_as_bands() {
    let mut s = open(clock_and_glitch());
    let vid = s.focus;
    let bands = |s: &mut Session| s.scene(vid, 7.0).unwrap().bands;
    assert!(bands(&mut s).is_empty() && !s.has_bands());
    // a limit's failure: the glitch at 5000
    s.apply(Command::Measure(MeasureCmd::On(true))).unwrap();
    s.apply(Command::Measure(MeasureCmd::Scope(Scope::Whole))).unwrap();
    s.apply(Command::Measure(MeasureCmd::Limit {
        line: "g".into(),
        quantity: Quantity::High,
        limit: Some(Limit {
            min: Some(10e-6),
            max: None,
        }),
    }))
    .unwrap();
    run_jobs(&mut s);
    assert!(s.has_bands());
    let b = bands(&mut s);
    assert_eq!(b.len(), 1);
    assert_eq!((b[0].kind, b[0].index, b[0].count), (BandKind::Limits, 0, 1));
    // at 1000 px over 10,000 ticks: 5000 is x 500 (at least 2 px wide)
    assert!((b[0].x0 - 500.0).abs() < 0.6 && b[0].x1 >= b[0].x0 + 2.0, "{:?}", b[0]);
    // the pattern's hits: every rising edge of clk, 500 of them, merged where closer than a pixel
    s.apply(Command::Pattern(PatternCmd::Term {
        line: "clk".into(),
        level: Level::X,
        edge: Edge::Rising,
    }))
    .unwrap();
    s.apply(Command::Pattern(PatternCmd::Run)).unwrap();
    run_jobs(&mut s);
    let b = bands(&mut s);
    let hits: Vec<_> = b.iter().filter(|x| x.kind == BandKind::Pattern).collect();
    assert_eq!(hits.iter().map(|x| x.count).sum::<usize>(), 500);
    assert!(hits.len() < 500);
    // zoomed in: one band a hit, the first in view first
    s.apply(Command::ShowRange { t0: 1000.0, t1: 1100.0 }).unwrap();
    let b = bands(&mut s);
    let hits: Vec<_> = b.iter().filter(|x| x.kind == BandKind::Pattern).collect();
    assert!(hits.iter().all(|x| x.count == 1));
    assert_eq!(hits.len(), 5, "{hits:?}");
    // a band clicked shows its hit
    let c = hits[1].command();
    s.apply(c).unwrap();
    let h = s.pattern.found.as_ref().unwrap().hits[hits[1].index];
    assert_eq!(s.cursors[0], Some(h.at));
    assert!(bands(&mut s).iter().any(|x| x.kind == BandKind::Pattern && x.current));
    // the delays out of line: g's edges to clk's next rising edge are 8 or 10 ticks, past a limit of 5 µs
    s.apply(Command::Fit).unwrap();
    s.apply(Command::Delays(DelayCmd::From {
        line: Some("g".into()),
        edge: EdgeSel::Any,
    }))
    .unwrap();
    s.apply(Command::Delays(DelayCmd::To {
        line: Some("clk".into()),
        edge: EdgeSel::Rising,
    }))
    .unwrap();
    s.apply(Command::Delays(DelayCmd::Limit(Some(Limit {
        min: None,
        max: Some(5e-6),
    }))))
    .unwrap();
    run_jobs(&mut s);
    let t = s.delays.table.clone().unwrap();
    let fails: Vec<usize> = (0..t.rows.len())
        .filter(|&i| t.fails_limit(t.rows[i].delay(), 1e6))
        .collect();
    assert!(!fails.is_empty());
    let b = bands(&mut s);
    let d: Vec<_> = b.iter().filter(|x| x.kind == BandKind::Delays).collect();
    assert_eq!(d.iter().map(|x| x.count).sum::<usize>(), fails.len());
    assert!(d.iter().all(|x| x.strong));
    // turned off one kind at a time (the palette's toggle too)
    s.apply(Command::SetBands {
        kind: BandKind::Pattern,
        on: false,
    })
    .unwrap();
    assert!(!bands(&mut s).iter().any(|x| x.kind == BandKind::Pattern));
    assert_eq!(
        s.command_for("bands.pattern"),
        Some(Command::SetBands {
            kind: BandKind::Pattern,
            on: true
        })
    );
    for k in [BandKind::Limits, BandKind::Delays] {
        s.apply(Command::SetBands { kind: k, on: false }).unwrap();
    }
    assert!(bands(&mut s).is_empty() && !s.has_bands());
    let (_, st) = get(&mut s, "/api/state", "");
    assert_eq!(st["bands"], json!({"limits": false, "pattern": false, "delays": false}));
}

#[test]
fn a_parallel_bus_in_the_pattern_and_the_limits() {
    let mut s = open(counter());
    s.apply(Command::AddBus {
        name: "cnt".into(),
        lines: vec!["d2".into(), "d1".into(), "d0".into()],
        radix: Radix::Hex,
    })
    .unwrap();
    assert!(
        s.bus_sources()
            .iter()
            .any(|(b, l)| *b == BusSource::Parallel("cnt".into()) && l == "cnt")
    );
    let cnt = |cmp| BusCond {
        source: BusSource::Parallel("cnt".into()),
        cmp,
    };
    // clk rising while the counter is 5: steps 5, 13, ... 997
    s.apply(Command::Pattern(PatternCmd::Set(Pattern {
        terms: vec![Term {
            line: "clk".into(),
            level: Level::X,
            edge: Edge::Rising,
        }],
        width: None,
        bus: Some(cnt(ValueCmp::Eq(5))),
        analog: None,
    })))
    .unwrap();
    s.apply(Command::Pattern(PatternCmd::Run)).unwrap();
    run_jobs(&mut s);
    let f = s.pattern.found.clone().unwrap();
    let want: Vec<Tick> = (0..1000).filter(|k| k % 8 == 5).map(|k| k * 10 + 5).collect();
    assert_eq!(f.hits.iter().map(|h| h.at).collect::<Vec<_>>(), want);
    // the value alone: each stretch while it is 6 or 7
    s.apply(Command::Pattern(PatternCmd::Clear)).unwrap();
    s.apply(Command::Pattern(PatternCmd::BusText {
        stage: None,
        source: Some(BusSource::Parallel("cnt".into())),
        text: "6..7".into(),
    }))
    .unwrap();
    assert_eq!(s.pattern.pattern.bus, Some(cnt(ValueCmp::In(6, 7))));
    s.apply(Command::Pattern(PatternCmd::Run)).unwrap();
    run_jobs(&mut s);
    let f = s.pattern.found.clone().unwrap();
    assert_eq!(f.count, 125);
    assert!(
        f.hits
            .iter()
            .all(|h| h.t0 % 80 == 60 && h.t1 - h.t0 == 20 || h.t1 == 10_000)
    );
    // a value typed wrong; a bus that is not there
    assert!(
        s.apply(Command::Pattern(PatternCmd::BusText {
            stage: None,
            source: Some(BusSource::Parallel("cnt".into())),
            text: "six".into(),
        }))
        .is_err()
    );
    s.apply(Command::Pattern(PatternCmd::Bus(Some(BusCond {
        source: BusSource::Parallel("nope".into()),
        cmp: ValueCmp::Eq(1),
    }))))
    .unwrap();
    assert!(s.apply(Command::Pattern(PatternCmd::Run)).is_err());
    // the measurements: the bus's value over each stretch, a limit of 5 at most fails at each 6 and 7
    s.apply(Command::Measure(MeasureCmd::On(true))).unwrap();
    s.apply(Command::Measure(MeasureCmd::Scope(Scope::Whole))).unwrap();
    assert!(
        s.apply(Command::Measure(MeasureCmd::Bus {
            source: BusSource::Parallel("nope".into()),
            on: true
        }))
        .is_err()
    );
    s.apply(Command::Measure(MeasureCmd::Bus {
        source: BusSource::Parallel("cnt".into()),
        on: true,
    }))
    .unwrap();
    s.apply(Command::Measure(MeasureCmd::LimitText {
        line: "cnt".into(),
        quantity: Quantity::Value,
        min: "".into(),
        max: "0x5".into(),
    }))
    .unwrap();
    run_jobs(&mut s);
    let t = s.measures.table.clone().unwrap();
    let c = t.check("cnt", Quantity::Value).unwrap();
    assert_eq!((c.checked, c.failed), (1000, 250));
    assert_eq!(t.fails_total, 250);
    assert_eq!((t.fails[0].t0, t.fails[0].t1, t.fails[0].value), (60, 70, 6.0));
    let v = s.measure_view();
    let l = v.lines.iter().find(|l| l.name == "cnt").unwrap();
    assert!(l.bus && l.stats[0].min.starts_with("0 (0x0)") && l.stats[0].max.starts_with("7 (0x7)"));
    assert_eq!(l.stats[0].mean, "3.50");
    assert_eq!(l.quantities.len(), 1);
    // kept with the setup (view/measures.json)
    let j = serde_json::to_value(&s.measures.setup).unwrap();
    assert_eq!(j["buses"], json!([{"Parallel": "cnt"}]));
    assert_eq!(j["lines"]["cnt"]["limits"]["value"]["max"], json!(5.0));
    // through the API, in its unit
    let (_, m) = get(&mut s, "/api/measure", "scope=whole&lines=cnt");
    assert_eq!(m["lines"][0]["kind"], json!("bus"));
    assert_eq!(m["lines"][0]["values"]["value"]["max"], json!(7.0));
    assert_eq!(m["checks"][0]["failed"], json!(250));
}

#[test]
fn words_of_an_analysis_in_the_pattern_and_the_limits() {
    let mut s = open(uart_pair());
    let words: Vec<(BusSource, String)> = s
        .bus_sources()
        .into_iter()
        .filter(|(b, _)| matches!(b, BusSource::Words { .. }))
        .collect();
    assert!(!words.is_empty(), "{:?}", s.bus_sources());
    // the source whose words are TX's: 24 × "*IDN?\n", so 24 '?'
    let (src, label) = words
        .iter()
        .find(|(b, _)| match s.resolve_bus(b).unwrap() {
            Resolved::Words(w) => w.iter().filter(|w| w.v == b'?' as u64).count() == 24,
            _ => false,
        })
        .cloned()
        .expect("TX's bytes");
    let Resolved::Words(w) = s.resolve_bus(&src).unwrap() else {
        panic!()
    };
    s.apply(Command::Pattern(PatternCmd::Bus(Some(BusCond {
        source: src.clone(),
        cmp: ValueCmp::Eq(b'?' as u64),
    }))))
    .unwrap();
    s.apply(Command::Pattern(PatternCmd::Run)).unwrap();
    run_jobs(&mut s);
    let f = s.pattern.found.clone().unwrap();
    let want: Vec<Tick> = w.iter().filter(|x| x.v == b'?' as u64).map(|x| x.s).collect();
    assert_eq!(f.hits.iter().map(|h| h.at).collect::<Vec<_>>(), want);
    // the words' limits: printable ASCII but '*', each '*' fails
    s.apply(Command::Measure(MeasureCmd::On(true))).unwrap();
    s.apply(Command::Measure(MeasureCmd::Scope(Scope::Whole))).unwrap();
    s.apply(Command::Measure(MeasureCmd::Bus {
        source: src.clone(),
        on: true,
    }))
    .unwrap();
    s.apply(Command::Measure(MeasureCmd::Limit {
        line: label.clone(),
        quantity: Quantity::Value,
        limit: Some(Limit {
            min: Some(b'*' as f64 + 1.0),
            max: None,
        }),
    }))
    .unwrap();
    run_jobs(&mut s);
    let t = s.measures.table.clone().unwrap();
    let c = t.check(&label, Quantity::Value).unwrap();
    let low = w.iter().filter(|x| x.v <= b'*' as u64).count() as u64;
    assert_eq!((c.checked, c.failed), (w.len() as u64, low));
    assert!(low >= 48, "{low}"); // '*' and '\n' of each question
}
