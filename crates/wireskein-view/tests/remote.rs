//! The automation API's requests answered by the core (`remote::handle`): the state, the claims, rows in a range,
//! the measurements of a range, commands given as JSON and their outcomes, a command that waits for its jobs.

use serde_json::{Value, json};
use std::sync::Arc;
use wireskein_view::command::Command;
use wireskein_view::document::{Document, Source};
use wireskein_view::remote::{self, Request};
use wireskein_view::{Session, Tick};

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

/// A UART line saying "hello world\n" 20 times, and a clock of 20-tick periods.
fn recording() -> wireskein_io::Capture {
    let msgs: Vec<(Tick, &[u8])> = (0..20).map(|k| (1000 + k * 20_000, &b"hello world\n"[..])).collect();
    let clk: Vec<Tick> = (1..20_000).map(|k| k * 10).collect();
    capture(420_000, vec![uart("TX", &msgs), line("clk", 0, clk)])
}

/// A UART pair: a controller's questions on TX, its answers on RX (as a terminal would show them).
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

fn session() -> Session {
    session_of(recording())
}

fn session_of(cap: wireskein_io::Capture) -> Session {
    let mut s = Session::new();
    let doc = Document::from_capture(cap.clone(), "test", Source::Memory(Arc::new(cap)), 0, &[], &[]).unwrap();
    s.open(doc);
    s.apply(Command::Resize { width: 1000.0 }).unwrap();
    s.apply(Command::Fit).unwrap();
    s
}

fn run_jobs(s: &mut Session) {
    while s.step_jobs(1 << 12) {}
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

fn post(s: &mut Session, body: Value) -> remote::Reply {
    let b = body.to_string();
    remote::handle(
        s,
        &Request {
            method: "POST",
            path: "/api/command",
            query: "",
            body: b.as_bytes(),
        },
    )
}

#[test]
fn state_and_commands() {
    let mut s = Session::new();
    let (code, st) = get(&mut s, "/api/state", "");
    assert_eq!(
        (code, st["api"].clone(), st["recording"].clone()),
        (200, json!(1), Value::Null)
    );
    let mut s = session();
    run_jobs(&mut s);
    let (_, st) = get(&mut s, "/api/state", "");
    assert_eq!(st["recording"]["lines"], json!(["TX", "clk"]));
    assert_eq!(st["recording"]["tick_hz"], json!(1e6));
    assert_eq!(st["view"]["focused"]["from"]["t"], json!(0));
    assert_eq!(st["busy"], json!(false));
    // a command as the core's own JSON: the view shown; a list of them in turn
    let r = post(&mut s, json!({"ShowRange": {"t0": 1000.0, "t1": 3000.0}}));
    assert_eq!((r.status, r.body["ok"].clone()), (200, json!(true)));
    let r = post(
        &mut s,
        json!([
            {"AddMarker": {"t": 1500, "name": "here"}},
            {"SetCursor": {"which": "A", "t": 1000}},
            {"SetCursor": {"which": "B", "t": 1250}},
            {"SelectRange": {"t0": 100, "t1": 900}},
        ]),
    );
    assert_eq!(r.body["outcomes"].as_array().unwrap().len(), 4);
    let (_, st) = get(&mut s, "/api/state", "");
    assert_eq!(st["view"]["focused"]["from"]["t"], json!(1000));
    assert_eq!(st["view"]["focused"]["to"]["s"], json!(0.003));
    assert_eq!(st["markers"][0]["name"], json!("here"));
    assert_eq!(st["markers"][0]["at"]["t"], json!(1500));
    assert_eq!(st["cursors"]["delta_s"], json!(0.00025));
    assert_eq!(st["selection"]["from"]["t"], json!(100));
    // an error said, with what was done before it
    let r = post(&mut s, json!([{"ClearCursors": null}, {"OpenPart": 7}]));
    assert_eq!(r.status, 422);
    assert_eq!(r.body["ok"], json!(false));
    assert_eq!(r.body["done"].as_array().unwrap().len(), 1);
    // not a command, not JSON, not a path
    assert_eq!(post(&mut s, json!({"NoSuch": 1})).status, 400);
    let r = remote::handle(
        &mut s,
        &Request {
            method: "POST",
            path: "/api/command",
            query: "",
            body: b"{",
        },
    );
    assert_eq!(r.status, 400);
    assert_eq!(get(&mut s, "/api/nope", "").0, 404);
    // what only the frontend does comes back for it to do
    let r = post(&mut s, json!({"Ui": "ShowStats"}));
    assert_eq!(r.ui.len(), 1);
    assert_eq!(r.body["outcomes"][0]["kind"], json!("ui"));
    // an export's text inline
    let r = post(&mut s, json!({"ExportTable": {"list": 1, "format": "Csv"}}));
    assert_eq!(r.body["outcomes"][0]["kind"], json!("text"));
    // the catalogue
    let (_, c) = get(&mut s, "/api/commands", "");
    assert!(c.as_array().unwrap().iter().any(|x| x["id"] == "view.zoom_in"));
}

#[test]
fn claims_rows_and_a_command_that_waits() {
    let mut s = session_of(uart_pair());
    // analyze again with hints, answered once its jobs are done (the frontend holds the reply)
    run_jobs(&mut s);
    // (a reading refused, as the GUI's "not this" makes it)
    let hints = json!({"reject": [{"protocol": "spi", "lines": ["TX", "RX"]}]});
    let mut r = post(&mut s, json!({"command": {"Analyze": {"hints": hints}}, "wait": true}));
    assert!(r.wait);
    assert!(s.busy());
    run_jobs(&mut s);
    let mut deliveries = vec![];
    while let Some(d) = s.take_delivery() {
        deliveries.push(d);
    }
    remote::finish_wait(&s, &mut r, deliveries);
    assert_eq!(r.body["busy"], json!(false));
    let (_, c) = get(&mut s, "/api/claims", "");
    let claims = c["claims"].as_array().unwrap();
    let k = claims
        .iter()
        .position(|c| c["protocol"] == "uart")
        .unwrap_or_else(|| panic!("a UART claim: {c}"));
    assert_eq!(claims[k]["roles"][0]["line"], json!("TX"));
    let layers = claims[k]["layers"].as_array().unwrap();
    // its bytes: a layer of a row a byte (24 × 6 on TX)
    let lk = layers
        .iter()
        .position(|l| l["rows"] == json!(144))
        .unwrap_or_else(|| panic!("a layer of bytes: {c}"));
    // the rows of the first question, and paged
    let (code, rows) = get(&mut s, "/api/rows", &format!("claim={k}&layer={lk}&t0=0&t1=7000"));
    assert_eq!(code, 200, "{rows}");
    assert_eq!(rows["total"], json!(6), "{rows}");
    let r0 = &rows["rows"][0];
    assert_eq!(r0["t0"], json!(1000), "{rows}");
    assert_eq!(r0["s0"], json!(0.001));
    assert_eq!(r0["status"], json!("ok"));
    assert!(r0["fields"].is_object());
    assert!(!r0["text"].as_str().unwrap().is_empty());
    // the same range as times typed
    let (_, rows2) = get(&mut s, "/api/rows", &format!("claim={k}&layer={lk}&from=0&to=7ms"));
    assert_eq!(rows2["total"], rows["total"]);
    let (_, all) = get(&mut s, "/api/rows", &format!("claim={k}&layer={lk}&first=1&count=2"));
    assert_eq!(all["rows"].as_array().unwrap().len(), 2);
    assert_eq!(all["rows"][0]["row"], json!(1));
    // a list's rows as it shows them
    let (code, l) = get(&mut s, "/api/rows", "list=1&count=3");
    assert_eq!(code, 200);
    assert!(l["columns"].as_array().unwrap().len() >= 3);
    // refused: no claim, a layer not there, a range empty
    assert_eq!(get(&mut s, "/api/rows", "").0, 400);
    assert_eq!(get(&mut s, "/api/rows", &format!("claim={k}&layer=99")).0, 400);
    assert_eq!(get(&mut s, "/api/rows", &format!("claim={k}&t0=5&t1=5")).0, 400);
}

#[test]
fn measurements_of_a_range() {
    let mut s = session();
    run_jobs(&mut s);
    let (code, m) = get(&mut s, "/api/measure", "t0=0&t1=1000&lines=clk");
    assert_eq!(code, 200, "{m}");
    let clk = &m["lines"][0];
    assert_eq!(clk["name"], json!("clk"));
    // a period of 20 µs, 50 kHz, half the time high
    assert_eq!(clk["values"]["period"]["mean"], json!(2e-5));
    assert_eq!(clk["values"]["frequency"], json!(50_000.0));
    assert_eq!(clk["values"]["duty"]["mean"], json!(0.5));
    // the limits set are checked
    s.apply(Command::Measure(wireskein_view::stats::MeasureCmd::LimitText {
        line: "clk".into(),
        quantity: wireskein_view::limits::Quantity::Period,
        min: "".into(),
        max: "15us".into(),
    }))
    .unwrap();
    let (_, m) = get(&mut s, "/api/measure", "from=0&to=1ms&lines=clk");
    assert_eq!(m["checks"][0]["pass"], json!(false));
    assert_eq!(m["checks"][0]["failed"], json!(49));
    assert_eq!(m["fails"][0]["quantity"], json!("period"));
    assert_eq!(m["fails_total"], json!(49));
    // by scope; the selection when none: refused
    let (code, m) = get(&mut s, "/api/measure", "scope=whole&lines=TX");
    assert_eq!(code, 200);
    assert_eq!(m["to"]["t"], json!(420_000));
    assert_eq!(get(&mut s, "/api/measure", "scope=selection").0, 400);
    assert_eq!(get(&mut s, "/api/measure", "lines=nope").0, 400);
}

#[test]
fn what_changed_told_as_events() {
    use wireskein_view::events::{EVERY, Watch};
    let kinds = |v: &[Value]| {
        v.iter()
            .map(|e| e["kind"].as_str().unwrap().to_string())
            .collect::<Vec<_>>()
    };
    let mut s = session();
    run_jobs(&mut s);
    let mut w = Watch::new();
    // the first look tells nothing
    assert!(w.poll(&s, 0.0).is_empty());
    // a marker added, then taken away
    s.apply(Command::AddMarker {
        t: Some(5000),
        name: Some("here".into()),
    })
    .unwrap();
    let e = w.poll(&s, 0.1);
    assert_eq!(kinds(&e), ["marker"]);
    assert_eq!(
        (e[0]["name"].clone(), e[0]["at"]["t"].clone()),
        (json!("here"), json!(5000))
    );
    let id = e[0]["id"].as_u64().unwrap() as u32;
    s.apply(Command::RemoveMarker(wireskein_view::markers::MarkerId(id)))
        .unwrap();
    assert_eq!(kinds(&w.poll(&s, 0.2)), ["marker_removed"]);
    // the view moved: told at once, then at most every EVERY seconds (the last place once it is still)
    s.apply(Command::ShowRange { t0: 0.0, t1: 10_000.0 }).unwrap();
    let e = w.poll(&s, 1.0);
    assert_eq!(kinds(&e), ["view"]);
    assert_eq!(e[0]["from"]["t"], json!(0));
    s.apply(Command::ShowRange {
        t0: 1000.0,
        t1: 11_000.0,
    })
    .unwrap();
    assert!(w.poll(&s, 1.0 + EVERY / 2.0).is_empty());
    assert!(w.pending(&s));
    s.apply(Command::ShowRange {
        t0: 2000.0,
        t1: 12_000.0,
    })
    .unwrap();
    let e = w.poll(&s, 1.0 + EVERY * 1.1);
    assert_eq!(kinds(&e), ["view"]);
    assert_eq!(e[0]["from"]["t"], json!(2000));
    assert!(w.poll(&s, 5.0).is_empty());
    // analysed: the jobs' progress, the analysis, all done
    s.apply(Command::Analyze { hints: json!({}) }).unwrap();
    // (seen busy before the jobs run)
    let mut seen = kinds(&w.poll(&s, 5.5));
    assert!(w.pending(&s));
    let mut t = 6.0;
    loop {
        let more = s.step_jobs(1 << 10);
        t += EVERY;
        seen.extend(kinds(&w.poll(&s, t)));
        if !more {
            break;
        }
    }
    seen.extend(kinds(&w.poll(&s, t + 1.0)));
    assert!(seen.contains(&"analysis".to_string()), "{seen:?}");
    assert_eq!(seen.last().map(|x| x.as_str()), Some("jobs_done"), "{seen:?}");
    // a command refused, then the recording closed
    assert!(s.apply(Command::OpenPart(9)).is_err());
    assert_eq!(kinds(&w.poll(&s, t + 2.0)), ["error"]);
    s.apply(Command::Close).unwrap();
    // a question first (the marker taken away is not saved), then closed once answered
    assert_eq!(kinds(&w.poll(&s, t + 3.0)), ["confirm"]);
    s.apply(Command::Unsaved(wireskein_view::session::Answer::Discard))
        .unwrap();
    let k = kinds(&w.poll(&s, t + 4.0));
    assert!(k.contains(&"closed".to_string()), "{k:?}");
}
