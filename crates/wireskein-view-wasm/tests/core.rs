//! The web's JSON layer driven as the core worker drives it (natively: the same Rust as the wasm): commands and
//! pointer events in, frames, state, lists and downloads out; analyze run apart (the engine) and given back.

use serde_json::{Value, json};
use wireskein_view_wasm::core::{Core, Engine};

fn data(rel: &str) -> Vec<u8> {
    let p = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../tests/data")
        .join(rel);
    std::fs::read(&p).unwrap_or_else(|e| panic!("{}: {e}", p.display()))
}

fn state(c: &Core) -> Value {
    c.state()
}

/// Every job run here, remote ones through an engine opened on `bytes`; the reference's (`"ref"`) through an engine
/// of its own opened on the reference's bytes, as the core worker does.
fn settle(c: &mut Core, bytes: Option<(&str, &[u8])>) {
    let mut engine = Engine::new();
    if let Some((name, b)) = bytes {
        engine.set_bytes(name, b.to_vec());
    }
    let mut ref_engine: Option<(u64, Engine)> = None;
    for _ in 0..100_000 {
        while let Some(j) = c.take_remote() {
            let (part, req) = (j["part"].as_u64().unwrap() as usize, j["request"].to_string());
            let r = match j["ref"].as_u64() {
                Some(g) => {
                    if ref_engine.as_ref().map(|e| e.0) != Some(g) {
                        let (name, b) = c.other_bytes(g).expect("the reference's bytes");
                        let mut e = Engine::new();
                        e.set_bytes(&name, b.to_vec());
                        ref_engine = Some((g, e));
                    }
                    ref_engine.as_mut().unwrap().1.run(part, &req)
                }
                None => engine.run(part, &req),
            };
            c.finish_remote(j["id"].as_u64().unwrap(), &r);
        }
        if !c.step(64) && !c.busy() {
            return;
        }
    }
    panic!("jobs never ended");
}

fn frame(c: &mut Core) -> (Vec<f32>, Value) {
    let inst = c.frame(1, 1200.0, 600.0, 6.6, 0.016);
    let j: Value = serde_json::from_str(&c.frame_json).unwrap();
    (inst, j)
}

#[test]
fn commands_as_json() {
    let mut c = Core::new();
    assert_eq!(c.apply_json("\"Fit\"")["ok"], json!(false)); // nothing open
    assert_eq!(c.apply_json("{\"NoSuch\": 1}")["ok"], json!(false));
    let r = c.apply_json(&json!({"OpenSynth": {"changes": 200_000, "lines": 4}}).to_string());
    assert_eq!(r, json!({"ok": true}));
    assert_eq!(c.apply_json("\"Fit\""), json!({"ok": true}));
    assert_eq!(c.apply_json(&json!({"SetLang": "Ja"}).to_string()), json!({"ok": true}));
    let s = state(&c);
    assert_eq!(s["lang"], json!("ja"));
    assert_eq!(s["doc"]["lines"].as_array().unwrap().len(), 4);
    // a frontend's action comes back as "ui"
    assert_eq!(c.run_id("app.palette")["ui"], json!("OpenPalette"));
    assert_eq!(c.run_id("no.such")["ok"], json!(false));
}

#[test]
fn a_frame_before_the_jobs_and_after() {
    let mut c = Core::new();
    c.apply_json(&json!({"OpenSynth": {"changes": 2_000_000, "lines": 8}}).to_string());
    // drawn at once, nothing summarised yet: the lanes, the ruler and "not summarised" stretches
    let (inst, j) = frame(&mut c);
    assert!(inst.len() > 8 * 20, "{} floats", inst.len());
    assert_eq!(inst.len() % 8, 0);
    assert_eq!(j["open"], json!(true));
    assert!(j["areas"]["plot_l"].as_f64().unwrap() > 0.0);
    let texts = j["texts"].as_array().unwrap();
    assert!(texts.iter().any(|t| t[2] == json!("D0")), "the lane labels");
    assert!(
        texts.iter().any(|t| t[2].as_str().unwrap_or("").contains('%')),
        "the summaries' progress"
    );
    settle(&mut c, None);
    let (inst2, j2) = frame(&mut c);
    assert!(!inst2.is_empty());
    assert!(
        !j2["texts"]
            .as_array()
            .unwrap()
            .iter()
            .any(|t| t[2].as_str().unwrap_or("").contains("Summaries"))
    );
    let s = state(&c);
    assert_eq!(s["doc"]["summary"], json!(1.0));
    assert!(
        s["claims"]["claims"].as_array().is_some_and(|a| !a.is_empty()),
        "made-up claims"
    );
    // every colour code is a theme entry or 0xRRGGBB
    for k in inst2.chunks(8) {
        assert!(
            k[4] >= -(wireskein_view_wasm::paint::pal::N as f32) && k[4] < 16_777_216.0,
            "{k:?}"
        );
        assert!(k[6] == 0.0 || k[6] == 1.0);
    }
}

#[test]
fn the_pointer_as_commands() {
    let mut c = Core::new();
    c.apply_json(&json!({"OpenSynth": {"changes": 500_000, "lines": 4}}).to_string());
    let (_, j) = frame(&mut c);
    let a = &j["areas"];
    let (pl, lt) = (a["plot_l"].as_f64().unwrap(), a["lanes_top"].as_f64().unwrap());
    let vp0 = c.s.view().vp;
    // the wheel zooms in about the pointer
    let ev = |k: &str, x: f64, y: f64, extra: Value| {
        let mut e = json!({"k": k, "x": x, "y": y, "t": 0.0});
        e.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
        e.to_string()
    };
    c.pointer(1, &ev("move", pl + 300.0, lt + 10.0, json!({})));
    assert!(c.s.hover.is_some(), "the pointer's tick");
    c.pointer(1, &ev("wheel", pl + 300.0, lt + 10.0, json!({"dy": -200.0})));
    let vp1 = c.s.view().vp;
    assert!(vp1.tpp < vp0.tpp, "zoomed in");
    // a drag pans
    c.pointer(1, &ev("down", pl + 400.0, lt + 10.0, json!({"b": 0, "t": 0.0})));
    c.pointer(1, &ev("move", pl + 300.0, lt + 10.0, json!({"t": 16.0})));
    c.pointer(1, &ev("move", pl + 200.0, lt + 10.0, json!({"t": 32.0})));
    c.pointer(1, &ev("up", pl + 200.0, lt + 10.0, json!({"b": 0, "t": 40.0})));
    let vp2 = c.s.view().vp;
    assert!(vp2.t0 > vp1.t0, "moved to later times");
    // and keeps going a little (the inertia, frame by frame)
    frame(&mut c);
    assert!(c.s.view().vp.t0 > vp2.t0, "the inertia");
    // Shift+drag selects a range
    c.pointer(1, &ev("down", pl + 100.0, lt + 10.0, json!({"b": 0, "shift": true})));
    c.pointer(1, &ev("move", pl + 300.0, lt + 10.0, json!({"shift": true})));
    c.pointer(1, &ev("up", pl + 300.0, lt + 10.0, json!({"b": 0})));
    let (a0, b0) = c.s.selection.expect("a range selected");
    assert!(b0 > a0);
    // a right click asks for the menu; a click on the overview centres there
    c.pointer(1, &ev("down", pl + 50.0, lt + 10.0, json!({"b": 2})));
    let r = c.pointer(1, &ev("up", pl + 50.0, lt + 10.0, json!({"b": 2})));
    assert_eq!(r["menu"], json!([pl + 50.0, lt + 10.0]));
    // its entries carry the place: "Cursor A here" sent after the pointer left puts the cursor there
    let want = c.s.view().vp.t_of(50.0);
    assert!((r["at"]["t"].as_f64().unwrap() - want).abs() < 1e-6, "{}", r["at"]);
    let item = |id: &str| {
        r["items"]
            .as_array()
            .unwrap()
            .iter()
            .find(|i| i["id"] == id)
            .cloned()
            .expect("the entry")
    };
    c.pointer(1, r#"{"k": "leave", "x": 0, "y": 0}"#);
    assert!(c.s.hover.is_none());
    assert_eq!(c.apply_json(&item("cursor.a")["cmd"].to_string())["ok"], json!(true));
    assert_eq!(c.s.cursors[0], Some(want.round() as i64));
    c.pointer(1, &ev("down", pl + 10.0, 10.0, json!({"b": 0})));
    c.pointer(1, &ev("up", pl + 10.0, 10.0, json!({"b": 0})));
    assert!(c.s.view().vp.t0 < vp2.t0, "the overview's click went back to the start");
}

#[test]
fn two_fingers_zoom_and_move_the_view() {
    let mut c = Core::new();
    c.apply_json(&json!({"OpenSynth": {"changes": 500_000, "lines": 4}}).to_string());
    let (_, j) = frame(&mut c);
    let a = &j["areas"];
    let (pl, lt) = (a["plot_l"].as_f64().unwrap(), a["lanes_top"].as_f64().unwrap());
    let ev = |v: Value| v.to_string();
    // zoomed in a little first (a whole view cannot move)
    c.pointer(
        1,
        &ev(json!({"k": "wheel", "x": pl + 300.0, "y": lt + 10.0, "dy": -400.0})),
    );
    let vp0 = c.s.view().vp;
    // one finger down (a press, as a mouse's), then a second: the pinch lets it go (no click, no pan of its own)
    c.pointer(1, &ev(json!({"k": "down", "x": pl + 300.0, "y": lt + 10.0, "b": 0})));
    c.pointer(
        1,
        &ev(json!({"k": "pinch", "x": pl + 300.0, "y": lt + 10.0, "zoom": 1.0})),
    );
    let t_mid = vp0.t_of(300.0);
    // apart to twice as far: zoomed in twice about their middle (its tick stays under it)
    c.pointer(
        1,
        &ev(json!({"k": "pinch", "x": pl + 300.0, "y": lt + 10.0, "zoom": 2.0})),
    );
    let vp1 = c.s.view().vp;
    assert!(
        (vp1.tpp * 2.0 - vp0.tpp).abs() < vp0.tpp * 1e-6,
        "{} {}",
        vp1.tpp,
        vp0.tpp
    );
    assert!((vp1.t_of(300.0) - t_mid).abs() <= vp0.tpp, "the middle's tick stays");
    // their middle moved 100 px right: the view to earlier times by 100 px
    c.pointer(
        1,
        &ev(json!({"k": "pinch", "x": pl + 400.0, "y": lt + 10.0, "zoom": 1.0, "dx": 100.0})),
    );
    let vp2 = c.s.view().vp;
    assert!(
        (vp1.t0 - vp2.t0 - 100.0 * vp1.tpp).abs() < vp1.tpp,
        "{} {}",
        vp1.t0,
        vp2.t0
    );
    // the fingers lifted: the first one's press was let go, so its up is no click and no inertia
    c.pointer(1, &ev(json!({"k": "up", "x": pl + 400.0, "y": lt + 10.0, "b": 0})));
    frame(&mut c);
    assert_eq!(c.s.view().vp.t0, vp2.t0);
    assert!(c.s.selection.is_none());
}

#[test]
fn a_finger_held_still_asks_for_the_menu_or_selects_a_range() {
    let mut c = Core::new();
    c.apply_json(&json!({"OpenSynth": {"changes": 500_000, "lines": 4}}).to_string());
    let (_, j) = frame(&mut c);
    let a = &j["areas"];
    let (pl, lt) = (a["plot_l"].as_f64().unwrap(), a["lanes_top"].as_f64().unwrap());
    let ev = |v: Value| v.to_string();
    let vp0 = c.s.view().vp;
    // held, lifted still: the menu, no click (no cursor), the view as it was
    c.pointer(1, &ev(json!({"k": "down", "x": pl + 300.0, "y": lt + 10.0, "b": 0})));
    c.pointer(1, &ev(json!({"k": "long", "x": pl + 300.0, "y": lt + 10.0})));
    let o = c.pointer(1, &ev(json!({"k": "up", "x": pl + 300.0, "y": lt + 10.0, "b": 0})));
    assert!(o["menu"].is_array(), "{o}");
    // (the menu of a finger held still has its place as a right click's has)
    assert!(
        (o["at"]["t"].as_f64().unwrap() - c.s.view().vp.t_of(300.0)).abs() < 1e-6,
        "{o}"
    );
    assert!(
        o["items"].as_array().is_some_and(|i| i
            .iter()
            .any(|x| x["id"] == "marker.add" && x["cmd"]["AddMarker"]["t"].is_i64())),
        "{o}"
    );
    assert_eq!(c.s.view().vp.t0, vp0.t0);
    // held, then dragged: a range selected from where it was pressed, the view not zoomed to it, no menu
    c.pointer(1, &ev(json!({"k": "down", "x": pl + 200.0, "y": lt + 10.0, "b": 0})));
    c.pointer(1, &ev(json!({"k": "long", "x": pl + 200.0, "y": lt + 10.0})));
    c.pointer(1, &ev(json!({"k": "move", "x": pl + 260.0, "y": lt + 10.0})));
    c.pointer(1, &ev(json!({"k": "move", "x": pl + 400.0, "y": lt + 10.0})));
    let o = c.pointer(1, &ev(json!({"k": "up", "x": pl + 400.0, "y": lt + 10.0, "b": 0})));
    assert!(o["menu"].is_null(), "{o}");
    let sel = c.s.selection.expect("a range selected");
    assert!((sel.0 as f64 - vp0.t_of(200.0)).abs() <= vp0.tpp + 1.0, "{sel:?}");
    assert!((sel.1 as f64 - vp0.t_of(400.0)).abs() <= vp0.tpp + 1.0, "{sel:?}");
    assert_eq!(c.s.view().vp.t0, vp0.t0);
    assert_eq!(c.s.view().vp.tpp, vp0.tpp);
    // a long press after the finger moved (a pan going on): nothing
    c.pointer(1, &ev(json!({"k": "down", "x": pl + 300.0, "y": lt + 10.0, "b": 0})));
    c.pointer(1, &ev(json!({"k": "move", "x": pl + 340.0, "y": lt + 10.0})));
    c.pointer(1, &ev(json!({"k": "long", "x": pl + 300.0, "y": lt + 10.0})));
    let o = c.pointer(1, &ev(json!({"k": "up", "x": pl + 340.0, "y": lt + 10.0, "b": 0})));
    assert!(o["menu"].is_null(), "{o}");
}

#[test]
fn keys_palette_and_texts() {
    let mut c = Core::new();
    c.apply_json(&json!({"OpenSynth": {"changes": 100_000, "lines": 2}}).to_string());
    let r = c.key(false, false, false, "f");
    assert_eq!(r["bound"], json!(true));
    assert_eq!(c.key(false, false, false, "Q")["bound"], json!(false));
    c.apply_json(&json!({"SetLang": "Ja"}).to_string());
    let p = c.palette("zoom in");
    assert_eq!(p[0]["id"], json!("view.zoom_in"));
    assert_eq!(p[0]["label"], json!("拡大"));
    let t = c.texts();
    assert_eq!(t["panel.wave"], json!("波形"));
    assert_eq!(t["view.fit"], json!("全体を表示"));
    assert_eq!(t["web.drop"], json!("ドロップして記録を開く"));
    let k = c.keys();
    assert!(
        k.as_array()
            .unwrap()
            .iter()
            .any(|e| e["id"] == json!("view.fit") && e["keys"] == json!(["F"]))
    );
    assert!(
        c.protocols()
            .as_array()
            .unwrap()
            .iter()
            .any(|p| p["name"] == json!("i2c"))
    );
}

#[test]
fn analyze_apart_as_here() {
    let name = "i2c-controller-100k-nack.vcd";
    let bytes = data(&format!("p4x-i1/{name}"));
    // in place: the session runs every job itself
    let mut here = Core::new();
    assert_eq!(here.open_bytes(name, bytes.clone(), 0)["ok"], json!(true));
    while here.step(64) {}
    let a = here.state()["claims"].clone();
    // apart: analyze handed out to an engine and its document read back
    let mut c = Core::new();
    c.open_bytes(name, bytes.clone(), 0);
    let j = c.take_remote().expect("analyze runs apart");
    assert_eq!(j["request"], json!({"analyze": {}}));
    assert!(c.take_remote().is_none());
    assert_eq!(c.state()["claims"], Value::Null);
    let mut e = Engine::new();
    e.set_bytes(name, bytes.clone());
    let r = e.run(0, &j["request"].to_string());
    c.finish_remote(j["id"].as_u64().unwrap(), &r);
    settle(&mut c, None);
    let b = c.state()["claims"].clone();
    assert!(a["claims"].as_array().is_some_and(|x| !x.is_empty()), "{a}");
    assert_eq!(a, b);
    // the list's rows, exported
    let l = c.list(1, 0, 10);
    assert!(l["len"].as_u64().unwrap() > 0, "{l}");
    assert!(l["rows"][0].as_array().unwrap().len() >= 7);
    let out = c.apply_json(&json!({"ExportTable": {"list": 1, "format": "Csv"}}).to_string());
    assert!(out["text"]["name"].as_str().unwrap().ends_with(".csv"));
    assert!(out["text"]["text"].as_str().unwrap().starts_with("index,"));
    // a decode by hand runs apart too
    let roles = a["claims"][0]["roles"].clone();
    let bus = json!({"AddManualBus": {"protocol": "i2c", "pins": roles, "params": {}}});
    assert_eq!(c.apply_json(&bus.to_string())["ok"], json!(true), "{bus}");
    let j = c.take_remote().expect("decode runs apart");
    assert!(j["request"]["decode"]["buses"].is_array());
    let r = e.run(0, &j["request"].to_string());
    c.finish_remote(j["id"].as_u64().unwrap(), &r);
    assert_eq!(c.state()["claims"]["origin"], json!("Decode"));
}

#[test]
fn a_job_out_cancelled() {
    let name = "i2c-controller-100k-nack.vcd";
    let mut c = Core::new();
    c.open_bytes(name, data(&format!("p4x-i1/{name}")), 0);
    let j = c.take_remote().unwrap();
    assert!(c.take_cancelled_remote().is_empty());
    c.apply_json("\"CancelAllJobs\"");
    assert_eq!(c.take_cancelled_remote(), vec![j["id"].as_u64().unwrap()]);
    // a result coming back after is dropped
    c.finish_remote(j["id"].as_u64().unwrap(), "{\"doc\": {}}");
    assert_eq!(c.state()["claims"], Value::Null);
    let jobs = c.state()["jobs"].clone();
    assert!(
        jobs.as_array()
            .unwrap()
            .iter()
            .any(|x| x["state"] == json!("cancelled")),
        "{jobs}"
    );
}

#[test]
fn a_range_as_a_download() {
    let name = "mixed-1.wireskein";
    let mut c = Core::new();
    c.open_bytes(name, data(&format!("examples/{name}")), 0);
    let n = c.s.doc.as_ref().unwrap().n_ticks;
    assert!(c.range_bytes(None).is_err(), "no range selected");
    c.apply_json(&json!({"SelectRange": {"t0": n / 4, "t1": n / 2}}).to_string());
    c.apply_json(&json!({"AddMarker": {"t": n / 3, "name": "here"}}).to_string());
    let (file, bytes) = c.range_bytes(Some("0123456789abcdef0123456789abcdef".into())).unwrap();
    assert!(file.ends_with(".wireskein"), "{file}");
    assert_eq!(&bytes[..2], b"PK");
    // opened again: the range, with its marker moved to the range's start
    let mut d = Core::new();
    assert_eq!(d.open_bytes(&file, bytes, 0)["ok"], json!(true));
    let s = d.state();
    assert_eq!(s["doc"]["n_ticks"], json!(n / 2 - n / 4));
    let m = s["markers"].as_array().unwrap();
    assert_eq!(m.len(), 1, "{m:?}");
    assert_eq!(m[0]["name"], json!("here"));
}

#[test]
fn the_bench_view() {
    let mut c = Core::new();
    c.apply_json(&json!({"OpenSynth": {"changes": 1_000_000, "lines": 4}}).to_string());
    frame(&mut c);
    let n = c.s.doc.as_ref().unwrap().n_ticks as f64;
    c.bench_view(1.0, 0, false);
    let w = c.s.view().vp.width as f64;
    assert!((c.s.view().vp.tpp - n / w).abs() < 1e-6);
    c.bench_view(100.0, 10, false);
    let vp = c.s.view().vp;
    assert!((vp.tpp - n / w / 100.0).abs() / vp.tpp < 1e-9);
    c.bench_view(1.0, 20, true);
    assert!((c.s.view().vp.tpp - n / w / 1.06f64.powi(20)).abs() / c.s.view().vp.tpp < 1e-9);
}

#[test]
fn markers_not_saved_are_asked_about_and_saved_as_a_download() {
    use wireskein_view_wasm::core::EngineChange;
    let name = "mixed-1.wireskein";
    let bytes = data(&format!("examples/{name}"));
    let mut c = Core::new();
    assert_eq!(c.engine_change(), EngineChange::Same, "nothing open, nothing told");
    c.open_bytes(name, bytes.clone(), 0);
    let first = c.generation().unwrap();
    assert!(matches!(c.engine_change(), EngineChange::Bytes(n, _) if n == name));
    assert_eq!(c.engine_change(), EngineChange::Same);
    let s = state(&c);
    assert!(s["unsaved"].is_null() && s["confirm"].is_null());
    let n = c.s.doc.as_ref().unwrap().n_ticks;
    c.apply_json(&json!({"AddMarker": {"t": n / 3, "name": "kept"}}).to_string());
    assert_eq!(state(&c)["unsaved"]["markers"], json!(true));

    // another file: asked first; cancel keeps the first
    let other = data("examples/mixed-0.wireskein");
    assert_eq!(c.open_bytes("mixed-0.wireskein", other.clone(), 0)["ok"], json!(true));
    let q = state(&c)["confirm"].clone();
    assert_eq!(q["title"], json!(name));
    assert_eq!(q["markers"], json!(true));
    assert_eq!(q["cancel"], json!(true));
    assert_eq!(q["then"], json!("command"));
    assert_eq!(c.generation(), Some(first), "nothing let go yet");
    assert_eq!(c.engine_change(), EngineChange::Same);
    c.apply_json(&json!({"Unsaved": "Cancel"}).to_string());
    assert!(state(&c)["confirm"].is_null());
    assert_eq!(c.generation(), Some(first));

    // asked again; save: the recording with its marker as a file, then the other opened
    c.open_bytes("mixed-0.wireskein", other, 0);
    let r = c.apply_json(&json!({"Unsaved": {"Save": {"path": null}}}).to_string());
    assert_eq!(r["file"]["name"], json!(name), "{r}");
    assert_eq!(r["file"]["mime"], json!("application/zip"));
    let file = c.take_file().unwrap();
    assert!(c.take_file().is_none(), "once");
    assert_eq!(c.s.doc.as_ref().unwrap().title, "mixed-0.wireskein");
    assert!(matches!(c.engine_change(), EngineChange::Bytes(n, _) if n == "mixed-0.wireskein"));
    let mut d = Core::new();
    d.open_bytes(name, file.to_vec(), 0);
    assert!(matches!(d.engine_change(), EngineChange::Bytes(..)));
    let m = state(&d)["markers"].clone();
    assert_eq!(m.as_array().unwrap().len(), 1, "{m}");
    assert_eq!(m[0]["name"], json!("kept"));
    // the rest of the file as it was: the same analysis
    settle(&mut d, Some((name, &file)));
    let mut e = Core::new();
    e.open_bytes(name, bytes.clone(), 0);
    settle(&mut e, Some((name, &bytes)));
    assert_eq!(state(&d)["claims"], state(&e)["claims"]);

    // saved by hand (Ctrl+S): a file, nothing unsaved after, the engine told of the new bytes
    d.apply_json(&json!({"AddMarker": {"t": 5, "name": "two"}}).to_string());
    assert!(d.engine_change() == EngineChange::Same, "told when it was opened");
    let r = d.key(true, false, false, "S");
    assert_eq!(r["file"]["name"], json!(name), "{r}");
    assert!(d.take_file().is_some());
    assert!(state(&d)["unsaved"].is_null());
    assert!(matches!(d.engine_change(), EngineChange::Bytes(..)));
    // a made-up recording has no bytes; nothing to ask about
    d.apply_json(&json!({"OpenSynth": {"changes": 1000, "lines": 2}}).to_string());
    assert!(state(&d)["confirm"].is_null());
    assert_eq!(d.engine_change(), EngineChange::None);
}

#[test]
fn a_made_up_analysis_in_short_steps() {
    // the core worker steps the jobs between frames: no step of the made-up analysis may hold it long
    let mut c = Core::new();
    c.apply_json(&json!({"OpenSynth": {"changes": 10_000_000, "lines": 4}}).to_string());
    let mut steps = 0;
    let mut longest = std::time::Duration::ZERO;
    while c.s.analysis().is_none() {
        let t = std::time::Instant::now();
        assert!(c.step(1) || c.s.analysis().is_some(), "jobs ended without an analysis");
        longest = longest.max(t.elapsed());
        steps += 1;
    }
    let rows = c.s.analysis().unwrap().claims[0].layers[0].len();
    assert_eq!(rows, 50_000);
    assert!(steps > 50_000 / wireskein_view::job::SYNTH_STEP, "{steps} steps");
    eprintln!("made-up analysis of {rows}: {steps} steps (with the summaries'), the longest {longest:?}");
}

#[test]
fn a_recording_compared_from_its_bytes() {
    let mut c = Core::new();
    let main = data("examples/mixed-1.wireskein");
    c.open_bytes("mixed-1.wireskein", main.clone(), 0);
    settle(&mut c, Some(("mixed-1.wireskein", &main)));
    assert_eq!(state(&c)["reference"], Value::Null);
    let (inst0, _) = frame(&mut c);
    // the annotations left out and the lanes lower than their own height (taller since 89400178), so the
    // reference's lanes fit in the panel
    c.apply_json(&json!({"SetAnnLayers": 0}).to_string());
    c.apply_json(&json!({"SetLaneScale": {"scale": 0.75}}).to_string());
    // another recording as the reference: aligned as both allow, drawn under the main one
    let r = c.open_reference_bytes("mixed-0.wireskein", data("examples/mixed-0.wireskein"));
    assert_eq!(r["ok"], json!(true), "{r}");
    settle(&mut c, None);
    let st = state(&c);
    let rf = &st["reference"];
    assert_eq!(rf["title"], json!("mixed-0.wireskein"));
    assert!(rf["by"].is_string() && rf["offset"].is_string(), "{rf}");
    let (inst1, j) = frame(&mut c);
    assert!(inst1.len() > inst0.len(), "its lanes drawn too");
    // the pointer over its lanes (the last lane's middle) hovers the reference
    let a = &j["areas"];
    let (pl, lt) = (a["plot_l"].as_f64().unwrap(), a["lanes_top"].as_f64().unwrap());
    let lanes = c.s.lanes();
    let k = lanes
        .iter()
        .position(|l| matches!(l.kind, wireskein_view::layout::LaneKind::RefDigital { .. }))
        .expect("a line of the reference");
    let top: f32 = lanes.iter().take(k).map(|l| l.height).sum();
    let y = lt + (top + lanes[k].height / 2.0) as f64;
    assert!(y < 560.0, "in the panel: {y}");
    let ev = json!({"k": "move", "x": pl + 200.0, "y": y, "t": 0.0}).to_string();
    c.pointer(1, &ev);
    assert!(c.s.hover.is_some());
    assert!(c.s.hover_ref.is_some(), "over a line of the reference");
    // aligned by hand, as the panel does
    let r = c.apply_json(&json!({"AlignReference": {"Offset": {"seconds": 0.001}}}).to_string());
    assert_eq!(r["ok"], json!(true), "{r}");
    let st = state(&c);
    assert_eq!(st["reference"]["by"], json!("offset"));
    assert!((st["reference"]["offset_s"].as_f64().unwrap() - 0.001).abs() < 1e-12);
    // and dragged by its header: as far as the pointer went, the view where it was
    let (_, j) = frame(&mut c);
    let a = &j["areas"];
    let (pl, lt) = (a["plot_l"].as_f64().unwrap(), a["lanes_top"].as_f64().unwrap());
    let lanes = c.s.lanes();
    let k = lanes
        .iter()
        .position(|l| matches!(l.kind, wireskein_view::layout::LaneKind::RefHeader { .. }))
        .expect("the reference's header");
    let top: f32 = lanes.iter().take(k).map(|l| l.height).sum();
    let y = lt + (top + lanes[k].height / 2.0) as f64;
    let at = |k: &str, x: f64| json!({"k": k, "x": pl + x, "y": y, "b": 0, "t": 0.0}).to_string();
    let over = c.pointer(1, &at("move", 200.0));
    assert!(over["tip"].is_string() && over["across"] == json!(true), "{over}");
    let vp = c.s.view().vp;
    c.pointer(1, &at("down", 200.0));
    assert_eq!(c.pointer(1, &at("move", 230.0))["across"], json!(true));
    c.pointer(1, &at("move", 250.0));
    c.pointer(1, &at("up", 250.0));
    assert_eq!(c.s.view().vp, vp);
    let moved = state(&c)["reference"]["offset_s"].as_f64().unwrap() - 0.001;
    let want = 50.0 * vp.tpp / c.s.doc.as_ref().unwrap().tick_hz;
    assert!((moved - want).abs() < want * 1e-3, "{moved} {want}");
    // cursors measure its lines too
    c.apply_json(&json!({"SetCursor": {"which": "A", "t": 0}}).to_string());
    let n = c.s.doc.as_ref().unwrap().n_ticks;
    c.apply_json(&json!({"SetCursor": {"which": "B", "t": n}}).to_string());
    assert!(state(&c)["measure"]["ref_pair"].is_array());
    // the differences of the two, as the panel lists them, stepped through and with another tolerance
    let main = c.s.doc.as_ref().unwrap();
    let rf = c.s.reference.as_ref().unwrap();
    let want = wireskein_view::compare::DiffWork::new(main, rf, None).run();
    settle(&mut c, None);
    let d = state(&c)["reference"]["differences"].clone();
    assert_eq!(d["finding"], json!(false), "{d}");
    assert_eq!(d["default"], json!(true));
    assert_eq!(d["count"], json!(want.items.len()), "{d}");
    if want.items.is_empty() {
        assert!(d["why"].is_string(), "{d}");
    } else {
        assert_eq!(d["items"][0]["name"], json!(want.items[0].name));
        assert_eq!(c.apply_json("\"NextDifference\"")["ok"], json!(true));
        assert!(state(&c)["reference"]["differences"]["shown"].is_number());
    }
    let r = c.apply_json(&json!({"SetDiffTolerance": {"seconds": 1.0}}).to_string());
    assert_eq!(r["ok"], json!(true), "{r}");
    assert_eq!(state(&c)["reference"]["differences"]["finding"], json!(true));
    settle(&mut c, None);
    let d = state(&c)["reference"]["differences"].clone();
    assert_eq!(
        (d["default"].clone(), d["tolerance_s"].clone()),
        (json!(false), json!(1.0))
    );
    assert_eq!(c.apply_json("\"CloseReference\"")["ok"], json!(true));
    assert_eq!(state(&c)["reference"], Value::Null);
}

/// The reference's analysis runs apart on its own bytes (`"ref"`: an engine of its own), its claims in the state
/// beside the main one's, its annotations drawn; lines of other names paired for the differences.
#[test]
fn the_reference_analysed_apart_and_its_lines_paired() {
    let mut c = Core::new();
    let main = data("examples/mixed-1.wireskein");
    c.open_bytes("mixed-1.wireskein", main.clone(), 0);
    settle(&mut c, Some(("mixed-1.wireskein", &main)));
    let mine = state(&c)["claims"]["claims"].clone();
    assert!(!mine.as_array().unwrap().is_empty());
    let r = c.open_reference_bytes("ref.wireskein", main.clone());
    assert_eq!(r["ok"], json!(true), "{r}");
    assert_eq!(state(&c)["reference"]["analysing"], json!(true));
    assert_eq!(state(&c)["reference"]["claims"], Value::Null);
    // handed out for the reference's bytes, not the main one's
    let g = c.s.reference.as_ref().unwrap().doc.generation;
    let j = c.take_remote().expect("its analysis runs apart");
    assert_eq!(j["ref"], json!(g));
    assert!(j["request"]["analyze"].is_object());
    let (name, bytes) = c.other_bytes(g).unwrap();
    assert_eq!((name.as_str(), bytes.len()), ("ref.wireskein", main.len()));
    let mut e = Engine::new();
    e.set_bytes(&name, bytes.to_vec());
    let out = e.run(j["part"].as_u64().unwrap() as usize, &j["request"].to_string());
    c.finish_remote(j["id"].as_u64().unwrap(), &out);
    settle(&mut c, None);
    let st = state(&c);
    let rf = &st["reference"];
    assert_eq!(rf["analysing"], json!(false));
    let titles = |v: &Value| -> Vec<Value> { v.as_array().unwrap().iter().map(|c| c["title"].clone()).collect() };
    assert_eq!(titles(&rf["claims"]["claims"]), titles(&mine));
    // the main one's as they were
    assert_eq!(titles(&st["claims"]["claims"]), titles(&mine));
    // its annotations under its lines; hidden as the panel hides them
    let ref_ann = |c: &Core| {
        c.s.lanes()
            .iter()
            .filter(|l| matches!(l.kind, wireskein_view::layout::LaneKind::RefAnn { .. }))
            .count()
    };
    assert!(ref_ann(&c) > 0);
    let (inst, _) = frame(&mut c);
    assert!(!inst.is_empty());
    let n_claims = rf["claims"]["claims"].as_array().unwrap().len();
    for i in 0..n_claims {
        let r = c.apply_json(&json!({"HideReferenceClaim": {"claim": i, "hidden": true}}).to_string());
        assert_eq!(r["ok"], json!(true), "{r}");
    }
    assert_eq!(ref_ann(&c), 0);
    assert_eq!(state(&c)["reference"]["claims"]["claims"][0]["hidden"], json!(true));

    // the pairs: by name at first, as the panel lists them
    let lines: Vec<String> = c.s.doc.as_ref().unwrap().lines.iter().map(|l| l.name.clone()).collect();
    assert!(lines.len() >= 2);
    let st = state(&c);
    let shown: Vec<_> = lines.iter().map(|l| json!({"key": l, "name": l})).collect();
    assert_eq!(st["reference"]["lines"], json!(shown));
    assert_eq!(
        st["reference"]["pairs"][0],
        json!({"main": lines[0], "name": lines[0], "reference": lines[0], "by_name": true})
    );
    // the main one's first line against the reference's second: differences between them
    let r = c.apply_json(&json!({"SetDiffPair": {"main": lines[0], "reference": lines[1]}}).to_string());
    assert_eq!(r["ok"], json!(true), "{r}");
    settle(&mut c, None);
    let st = state(&c);
    assert_eq!(
        st["reference"]["pairs"][0],
        json!({"main": lines[0], "name": lines[0], "reference": lines[1], "by_name": false})
    );
    let d = &st["reference"]["differences"];
    assert!(d["count"].as_u64().unwrap() > 0, "{d}");
    let first = d["items"]
        .as_array()
        .unwrap()
        .iter()
        .find(|x| x["name"] == json!(lines[0]))
        .expect("the pair's differences");
    assert_eq!(first["ref_name"], json!(lines[1]));
    let both = [&lines[0], &lines[1]].map(|l| json!(l).as_str().unwrap().to_string());
    assert_eq!(first["shown"], json!(both.join(" – ")));
    assert_eq!(c.apply_json("\"ResetDiffPairs\"")["ok"], json!(true));
    settle(&mut c, None);
    // the same recording, by name: nothing differs
    assert_eq!(state(&c)["reference"]["differences"]["count"], json!(0));
}

/// Served by `wireskein gui`: a recording fetched from its URL gives its file back with that URL (written back there),
/// a note added goes with it, and a run given as JSON (run.json's captures, the verification the server made) shows
/// its results, each with the section it shows.
#[test]
fn served_a_save_goes_back_and_a_run_is_given() {
    let bytes = data("i2c_bench/x035_100k/c0001.wireskein");
    let mut c = Core::new();
    let url = "/files/i2c_bench/x035_100k/c0001.wireskein";
    assert_eq!(
        c.open_bytes_from("c0001.wireskein", bytes.clone(), 0, url),
        json!({"ok": true})
    );
    assert_eq!(state(&c)["doc"]["origin"], json!(url));
    let note = json!({"AddNoteAt": {"text": "a note", "time": "2026-12-02T10:00:00+09:00"}});
    assert_eq!(c.apply_json(&note.to_string()), json!({"ok": true}));
    let s = state(&c);
    assert_eq!(s["unsaved"]["notes"], json!(true));
    assert_eq!(s["doc"]["notes"][0]["text"], json!("a note"));
    let r = c.run_id("marker.save");
    assert_eq!(r["file"]["origin"], json!(url), "{r}");
    assert_eq!(r["file"]["overwrite"], json!(false), "{r}");
    assert!(c.take_file().is_some());
    assert_eq!(state(&c)["unsaved"], Value::Null);

    // the server refused it (412: the file changed there): unsaved again, the question about the changed file;
    // overwrite anyway gives it back to be written over (`If-Match: *`), a download without its origin
    let refused = json!({"SaveRefused": {"origin": url}}).to_string();
    assert_eq!(c.apply_json(&refused), json!({"ok": true}));
    let s = state(&c);
    assert_eq!(s["unsaved"]["notes"], json!(true));
    assert_eq!(
        (&s["confirm"]["reason"], &s["confirm"]["then"], &s["confirm"]["cancel"]),
        (&json!("changed"), &json!("stay"), &json!(true))
    );
    let r = c.apply_json(&json!({"Unsaved": "Overwrite"}).to_string());
    assert_eq!(
        (&r["file"]["origin"], &r["file"]["overwrite"]),
        (&json!(url), &json!(true)),
        "{r}"
    );
    assert!(c.take_file().is_some() && state(&c)["confirm"].is_null());
    c.apply_json(&refused);
    let r = c.apply_json(&json!({"Unsaved": {"SaveCopy": {"path": null}}}).to_string());
    assert_eq!(
        (&r["file"]["origin"], &r["file"]["overwrite"]),
        (&Value::Null, &json!(false)),
        "{r}"
    );
    assert!(c.take_file().is_some() && state(&c)["unsaved"].is_null());

    // a run given: its captures at once, its capture from bytes, its verification later
    let run = json!({"OpenRunGiven": {"dir": "x035_100k", "captures": ["c0001.wireskein"]}});
    assert_eq!(c.apply_json(&run.to_string()), json!({"ok": true}));
    assert_eq!(c.open_run_capture_bytes(0, bytes, None, url), json!({"ok": true}));
    let s = state(&c);
    assert_eq!(s["run"]["dir"], json!("x035_100k"));
    assert_eq!(s["run"]["verified"], json!(false));
    assert_eq!(s["run"]["here"], json!("c0001.wireskein"));
    let report = json!({
        "results": [
            {"path": "t/a", "capture": "c0001.wireskein", "check": "i2c", "status": "ng", "reason": "no ack"},
            {"path": "t/b", "capture": null, "check": "level", "status": "ok", "reason": ""},
        ],
        "summary": {"ok": 1, "ng": 1, "unchecked": 0, "measured": 0, "segments": 2, "captures": 1},
    });
    let sections = json!([
        {"path": "t/a", "file": "c0001.wireskein", "part": 0, "window": [10, 2000], "why": ""},
        {"path": "t/b", "file": null, "part": null, "window": null, "why": "no capture inside the segment"},
    ]);
    let verified = json!({"RunVerified": {"dir": "x035_100k", "report": report, "sections": sections}});
    assert_eq!(c.apply_json(&verified.to_string()), json!({"ok": true}));
    let s = state(&c);
    let r = &s["run"];
    assert_eq!(r["verified"], json!(true));
    assert_eq!(
        r["summary"],
        json!("1 ok, 1 ng, 0 unchecked, 0 measured (2 segments, 1 captures)")
    );
    assert_eq!(r["ng"], json!(true));
    assert_eq!(r["results"][0]["section"], json!(0));
    assert_eq!(r["results"][1]["section"], Value::Null);
    assert_eq!(r["sections"][0]["ng"], json!(true));
    assert_eq!(r["sections"][0]["part"], json!(0));
    // the NG band on the recording: the previous NG shows it
    let _ = frame(&mut c);
    assert_eq!(c.run_id("run.prev_ng")["ok"], json!(true)); // the view fitted: the band is before its centre
    assert_eq!(
        c.apply_json(&json!({"ShowSection": 0}).to_string()),
        json!({"ok": true})
    );
}

#[test]
fn the_waveform_tools_as_json() {
    let mut c = Core::new();
    c.apply_json(&json!({"OpenSynth": {"changes": 200_000, "lines": 4}}).to_string());
    settle(&mut c, None);
    // the measurements: off until the panel says, then over the view (the lines and the analog one)
    assert_eq!(state(&c)["tools"]["measures"]["on"], json!(false));
    assert_eq!(
        c.apply_json(&json!({"Measure": {"On": true}}).to_string())["ok"],
        json!(true)
    );
    c.apply_json(&json!({"Measure": {"Scope": "Whole"}}).to_string());
    settle(&mut c, None);
    let s = state(&c);
    let lines = s["tools"]["measures"]["view"]["lines"].as_array().unwrap().clone();
    assert!(
        lines
            .iter()
            .any(|l| l["name"] == json!("D0") && l["stats"][0]["what"] == json!("Period"))
    );
    assert!(lines.iter().any(|l| l["analog"] == json!(true)));
    // every period of D0: the table, the histogram, the rows apart
    c.apply_json(&json!({"Periods": {"Line": "D0"}}).to_string());
    settle(&mut c, None);
    let v = state(&c)["tools"]["periods"]["view"].clone();
    let rows = v["rows"].as_u64().unwrap();
    assert!(rows > 10, "{v}");
    assert!(!v["bars"].as_array().unwrap().is_empty());
    let r = c.period_rows(3, 2);
    assert_eq!(r.as_array().unwrap().len(), 2);
    assert_eq!(r[0]["row"], json!(3));
    assert_eq!(
        c.apply_json(&json!({"Periods": {"Show": 3}}).to_string())["ok"],
        json!(true)
    );
    assert_eq!(c.period_rows(3, 1)[0]["shown"], json!(true));
    // a pattern searched as a job, its hits gone through
    for (line, level, edge) in [("D0", "X", "Rising"), ("D1", "High", "None")] {
        c.apply_json(&json!({"Pattern": {"Term": {"line": line, "level": level, "edge": edge}}}).to_string());
    }
    c.apply_json(&json!({"Pattern": {"Scope": "Whole"}}).to_string());
    assert_eq!(c.apply_json(&json!({"Pattern": "Run"}).to_string())["ok"], json!(true));
    assert_eq!(state(&c)["tools"]["pattern"]["busy"], json!(true));
    settle(&mut c, None);
    let p = state(&c)["tools"]["pattern"].clone();
    assert!(p["count"].as_u64().unwrap() > 0, "{p}");
    assert_eq!(c.apply_json(&json!({"Pattern": "Next"}).to_string())["ok"], json!(true));
    assert!(state(&c)["tools"]["pattern"]["cur"].is_u64());
    // a width condition as the panel sends it
    let w = json!({"Pattern": {"Width": {"of": {"Pulse": "D2"}, "cmp": "Lt", "a": 1e-6, "b": 0.0}}});
    assert_eq!(c.apply_json(&w.to_string())["ok"], json!(true));
    // a span typed, and each view's span as the field shows it
    assert_eq!(
        c.apply_json(&json!({"ViewTimeText": "10us..20us"}).to_string())["ok"],
        json!(true)
    );
    let sp = state(&c)["tools"]["spans"][0]["text"].as_str().unwrap().to_string();
    assert!(sp.starts_with("10.0000 µs..") && sp.ends_with("20.0000 µs"), "{sp}");
    assert_eq!(
        c.apply_json(&json!({"ViewTimeText": "later"}).to_string())["ok"],
        json!(false)
    );
    // the tabs' and the panels' commands are the frontend's
    for (id, ui) in [
        ("tab.new", "NewTab"),
        ("view.time", "FocusViewTime"),
        ("stats.show", "ShowStats"),
    ] {
        assert_eq!(c.run_id(id)["ui"], json!(ui));
    }
    assert_eq!(c.texts()["panel.periods"], json!("Every period"));
}

#[test]
fn the_automation_in_the_page_events_requests_and_a_picture() {
    let name = "i2c-controller-100k-nack.vcd";
    let bytes = data(&format!("p4x-i1/{name}"));
    let mut c = Core::new();
    let kinds = |v: &Value| -> Vec<String> {
        v["events"]
            .as_array()
            .unwrap()
            .iter()
            .map(|e| e["kind"].as_str().unwrap().to_string())
            .collect()
    };
    // the first look tells nothing; then what changed
    assert_eq!(kinds(&c.events(0.0)), Vec::<String>::new());
    c.open_bytes(name, bytes.clone(), 0);
    settle(&mut c, Some((name, &bytes)));
    let k = kinds(&c.events(1.0));
    assert!(
        k.contains(&"opened".to_string()) && k.contains(&"analysis".to_string()),
        "{k:?}"
    );
    // the desktop's API, answered by the core
    let st = c.api("GET", "/api/state", "", b"");
    assert_eq!(st["status"], json!(200));
    assert_eq!(st["body"]["recording"]["title"], json!(name));
    let rows = c.api("GET", "/api/rows", "claim=0&layer=0&count=3", b"");
    assert_eq!(rows["status"], json!(200), "{rows}");
    assert!(rows["body"]["rows"].as_array().unwrap().len() <= 3);
    assert_eq!(c.api("GET", "/api/none", "", b"")["status"], json!(404));
    assert_eq!(
        c.api("POST", "/api/command", "", b"{\"NoSuch\": 1}")["status"],
        json!(400)
    );
    // a command that waits for its jobs: held while they run apart, then with what they delivered
    let body = json!({"command": ["ExportAnalysis"], "wait": true}).to_string();
    let r = c.api("POST", "/api/command", "", body.as_bytes());
    assert_eq!(r["wait"], json!(true), "{r}");
    assert_eq!(c.api("GET", "/api/state", "", b"")["status"], json!(409));
    settle(&mut c, Some((name, &bytes)));
    assert!(c.take_delivery().is_none(), "the waiting request's own");
    let done = c.api_waiting(false, false).expect("answered");
    assert_eq!(done["status"], json!(200));
    let d = &done["body"]["deliveries"][0];
    assert_eq!(d["kind"], json!("text"), "{done}");
    assert!(d["name"].as_str().unwrap().ends_with(".analysis.json"));
    assert!(c.api_waiting(false, false).is_none());
    // a picture's frame: a view of its own over the range asked for, the user's views as they were
    let before = c.state()["views"].clone();
    let q = c.query_range("from=0.1ms&to=0.2ms").unwrap();
    assert!(q.is_some_and(|(a, b)| b > a));
    let inst = c.shot(None, q, 800.0, 300.0, 6.6).unwrap();
    assert!(inst.len() > 8 * 10);
    let fj: Value = serde_json::from_str(&c.frame_json).unwrap();
    assert!(fj["texts"].as_array().is_some_and(|t| !t.is_empty()));
    assert_eq!(c.state()["views"], before);
    assert!(c.shot(Some(99), None, 800.0, 300.0, 6.6).is_err());
    assert!(Core::new().shot(None, None, 800.0, 300.0, 6.6).is_err());
}

#[test]
fn the_summary_in_the_state_its_rows_lead_to_their_places() {
    let name = "uart_C_baud_offset.wireskein";
    let bytes = data("uart_truth/uart_C_baud_offset.wireskein");
    let mut c = Core::new();
    c.open_bytes(name, bytes.clone(), 0);
    // before the analysis: the recording, and its key (the screen brings the panel forward on a new one)
    let s = state(&c);
    assert_eq!(s["summary"]["doc"]["format"], json!("wireskein-summary/1"));
    assert_eq!(s["summary"]["doc"]["recording"]["file"], json!(name));
    assert_eq!(s["summary"]["key"][1], json!(name));
    settle(&mut c, Some((name, &bytes)));
    let s = state(&c);
    let doc = &s["summary"]["doc"];
    assert_eq!(doc["recording"]["complete"], json!(true));
    let buses = doc["buses"].as_array().unwrap();
    assert!(buses.iter().any(|b| b["protocol"] == json!("uart")), "{doc}");
    assert!(doc["verdict"].is_null());
    let rows = s["summary"]["rows"].as_array().unwrap();
    let bus = rows.iter().find(|r| r["section"] == json!("buses")).unwrap();
    assert_eq!(bus["go"]["Bus"]["claim"], buses[0]["claim"], "{bus}");
    // a row clicked: its first item chosen
    let go = json!({"ShowSummaryTarget": bus["go"]}).to_string();
    assert_eq!(c.apply_json(&go), json!({"ok": true}));
    assert_eq!(state(&c)["item"]["row"], json!(0));
    // in Japanese, its rows in Japanese
    c.apply_json(&json!({"SetLang": "Ja"}).to_string());
    let rows = state(&c)["summary"]["rows"].clone();
    assert!(
        rows.as_array()
            .unwrap()
            .iter()
            .any(|r| r["text"] == json!("データ欠落なし")),
        "{rows}"
    );
    // "Capture again at this rate": the capture's rate, its panel to the front
    let r = c.apply_json(&json!({"CaptureAtRate": {"rate_hz": 4000000}}).to_string());
    assert_eq!(r, json!({"ok": true, "ui": "Capture"}));
    assert_eq!(c.s.capture.settings.rate_hz, 4_000_000);
    // the palette's Summary brings it forward
    assert_eq!(c.run_id("app.summary"), json!({"ok": true, "ui": "ShowSummary"}));
}

/// The time under the pointer is written in the ruler's strip on a box of its own, never over the lanes (by the
/// frame's coordinates), beside the pointer's line and inside the plot at its right end too; a channel's name has
/// its roles after it, and a name under the pointer its tip.
#[test]
fn the_time_under_the_pointer_in_the_ruler_and_the_lanes_names_told() {
    let mut c = Core::new();
    c.apply_json(&json!({"OpenSynth": {"changes": 200_000, "lines": 4}}).to_string());
    settle(&mut c, None);
    let (_, j) = frame(&mut c);
    let a = j["areas"].clone();
    let f = |k: &str| a[k].as_f64().unwrap();
    let (pl, lt, rt, rb, w) = (f("plot_l"), f("lanes_top"), f("ruler_t"), f("ruler_b"), f("w"));
    let ev = |k: &str, x: f64, y: f64| json!({"k": k, "x": x, "y": y, "t": 0.0}).to_string();
    let mut j = j;
    for x in [pl + 300.0, w - 5.0] {
        c.pointer(1, &ev("move", x, lt + 10.0));
        j = frame(&mut c).1;
        let label = c.s.axis().label(c.s.hover.unwrap().0);
        let t = j["texts"]
            .as_array()
            .unwrap()
            .iter()
            .find(|t| t[2] == json!(label))
            .unwrap_or_else(|| panic!("the time {label} written"));
        let (tx, ty, font) = (t[0].as_f64().unwrap(), t[1].as_f64().unwrap(), t[5].as_f64().unwrap());
        assert!(t[8].is_number(), "on a box of its own");
        let bottom = ty + font.abs() * 1.3;
        assert!(
            ty >= rt && bottom <= rb && bottom <= lt,
            "{ty}..{bottom} in the ruler {rt}..{rb}, lanes at {lt}"
        );
        let tw = label.chars().count() as f64 * wireskein_view_wasm::paint::TIME_CHAR_PX as f64;
        assert!(tx >= pl && tx + tw <= w, "{tx} + {tw} inside {pl}..{w}");
    }
    // a made-up claim's line: its name, then its roles after it (x from the name's end)
    let texts = j["texts"].as_array().unwrap().clone();
    let tags: Vec<&Value> = texts
        .iter()
        .filter(|t| t[4].as_u64().unwrap() >= wireskein_view_wasm::paint::AFTER as u64)
        .collect();
    assert!(!tags.is_empty(), "a tag after a name");
    assert!(tags.iter().all(|t| t[2].as_str().unwrap().starts_with('(')));
    // the pointer over a channel's name: its tip, kept inside the panel
    let lanes = c.s.lanes();
    let lane = lanes.iter().position(|l| !l.tag.is_empty()).unwrap();
    let y: f32 = lanes[..lane].iter().map(|l| l.height).sum();
    c.pointer(1, &ev("move", 20.0, lt + y as f64 + 5.0));
    let (_, j) = frame(&mut c);
    let name = lanes[lane].label.clone();
    assert!(
        j["texts"]
            .as_array()
            .unwrap()
            .iter()
            .any(|t| t[6] == json!(3) && t[2].as_str().unwrap().starts_with(&name)),
        "the tip of {name}"
    );
}

/// I2C's START and STOP as the core lays them out (`scene::mark_rects`, on the bus's one row: `rows`), the web drawing
/// them alike: a mark at each instant and its letter beside it, where it fits.
#[test]
fn an_instant_drawn_as_its_mark_with_its_name_beside_it() {
    let name = "i2c-controller-100k-nack.vcd";
    let bytes = data(&format!("p4x-i1/{name}"));
    let mut c = Core::new();
    c.open_bytes(name, bytes.clone(), 0);
    settle(&mut c, Some((name, &bytes)));
    let a = c.s.analysis().expect("analysed");
    let (ci, li) = a
        .claims
        .iter()
        .enumerate()
        .find_map(|(ci, cl)| cl.layers.iter().position(|l| l.track.instant()).map(|li| (ci, li)))
        .expect("an I2C claim with its START / STOP");
    let start = a.claims[ci].layers[li].track.item(0).s as f64;
    c.apply_json(&json!({"ShowRange": {"t0": start - 50.0, "t1": start + 2000.0}}).to_string());
    let (_, j) = frame(&mut c);
    let texts = j["texts"].as_array().unwrap();
    let t = texts
        .iter()
        .find(|t| t[2] == json!("S"))
        .unwrap_or_else(|| panic!("S written: {texts:?}"));
    // beside its mark on the bus's one row (a START's letter left of it: its first word is right after it), room
    // for a capital wider than the digit the page measures (`MARK_TEXT_SLACK`)
    let x = t[0].as_f64().unwrap();
    let maxw = t[7].as_f64().unwrap();
    assert!(maxw >= 6.6 * 1.3, "{maxw}");
    assert!(x - maxw / 2.0 > j["areas"]["plot_l"].as_f64().unwrap(), "{x}");
}

/// A capture started on the web is said before it is run: the command that starts it leaves it held, the state
/// says "capturing" (the line of results, the Capture field, the waveform's middle), and only `run_capture` does
/// the work (the worker calls it once that state has gone to the screen). It ran inside the command, and the
/// screen stood still until the recording was there.
#[test]
fn a_capture_is_said_before_it_is_run() {
    let mut c = Core::new();
    c.s.ask_unsaved = false;
    assert_eq!(c.apply_json(&json!({"Capture": "Demo"}).to_string())["ok"], json!(true));
    assert!(!c.capture_held() && !c.busy());
    assert_eq!(
        c.apply_json(&json!({"Capture": "Start"}).to_string())["ok"],
        json!(true)
    );
    // held, not run: the state says it captures, nothing is read yet
    assert!(c.capture_held() && c.busy());
    let s = state(&c);
    assert_eq!(s["setup"]["capturing"], json!(true));
    assert_eq!(
        s["result_line"]["live"]["state"],
        json!("Capturing"),
        "{}",
        s["result_line"]
    );
    assert!(
        s["wave_note"].as_str().unwrap().starts_with("Capturing from "),
        "{}",
        s["wave_note"]
    );
    assert_eq!(s["doc"]["changes"], json!(0));
    let go = s["fields"]
        .as_array()
        .unwrap()
        .iter()
        .find(|f| f["field"] == json!("go"))
        .unwrap();
    assert_eq!(go["value"], json!("Stop"), "{go}");
    // another command meanwhile does not run it
    c.apply_json(&json!({"Resize": {"width": 900.0}}).to_string());
    assert!(c.capture_held());
    // run: the recording, being read
    assert!(c.run_capture());
    assert!(!c.capture_held());
    let s = state(&c);
    assert_eq!(s["setup"]["capturing"], json!(false));
    assert_eq!(s["result_line"]["live"], json!(null));
    assert_eq!(s["result_line"]["working"], json!(true));
    assert_eq!(s["wave_note"], json!(null));
    assert!(s["doc"]["changes"].as_u64().unwrap() > 0);
    let wireskein_view::document::Source::Bytes { name, bytes } = c.s.doc.as_ref().unwrap().source.clone() else {
        panic!("the web's capture is a file's bytes, for the engine")
    };
    settle(&mut c, Some((&name, &bytes)));
    let s = state(&c);
    assert_eq!(s["result_line"]["working"], json!(false));
    assert_eq!(s["result_line"]["headline"], json!("4 buses read"));
    // started again with its recording open: not taken here (it would take the recording's place) but handed to a
    // tab of its own (`take_capture_handoff`: the page gives it to a new tab's core), where it is held; stopped
    // while held, it ends without a recording of its own and nothing is left held
    let o = c.apply_json(&json!({"Capture": "Start"}).to_string());
    assert_eq!(o["ok"], json!(true), "{o}");
    assert!(!c.capture_held() && !c.s.capture.capturing(), "{o}");
    let handed = c.take_capture_handoff().expect("handed over");
    assert!(c.take_capture_handoff().is_none(), "once");
    let mut two = Core::new();
    assert_eq!(two.apply_json(&handed)["ok"], json!(true));
    assert!(two.capture_held());
    two.apply_json(&json!({"Capture": "Stop"}).to_string());
    two.run_capture();
    assert!(!two.capture_held() && !two.s.capture.capturing());
    assert!(c.s.doc.is_some(), "the recording before is as it was");
}

/// The demo's scene captured (taken at once, as the web's capture is), not yet read.
fn demo_captured() -> Core {
    use wireskein_view::capture::{CaptureCmd as K, Length};
    use wireskein_view::command::Command;
    let mut c = Core::new();
    c.s.ask_unsaved = false;
    for k in [K::Demo, K::SetLength(Length::Seconds(0.02))] {
        c.s.apply(Command::Capture(k)).unwrap();
        c.s.step_capture_tasks();
    }
    c.s.apply(Command::Capture(K::Start)).unwrap();
    assert!(c.s.step_capture_tasks());
    assert!(c.s.doc.is_some(), "{:?}", c.s.last_error);
    c
}

#[test]
fn the_screen_of_the_design_is_in_the_state() {
    // nothing open: the five tabs with their bands, the Capture tab shown with its fields, the line and the tables
    let mut c = Core::new();
    let s = state(&c);
    let tabs: Vec<&str> = s["ribbon"]
        .as_array()
        .unwrap()
        .iter()
        .map(|b| b["tab"].as_str().unwrap())
        .collect();
    assert_eq!(tabs, ["capture", "analysis", "tools", "view"]);
    assert_eq!(
        s["screen"],
        json!({"tab": "capture", "folded": true, "bottom": "results", "bottom_open": true, "card": false, "tools": []})
    );
    let fields: Vec<&str> = s["fields"]
        .as_array()
        .unwrap()
        .iter()
        .map(|f| f["field"].as_str().unwrap())
        .collect();
    assert_eq!(fields, ["device", "lines", "how", "trigger", "go", "optional"]);
    assert!(!s["result_line"]["headline"].as_str().unwrap().is_empty());
    assert_eq!(s["result_line"]["facts"], json!(""));
    assert!(s["chan_table"]["rows"].as_array().unwrap().is_empty());
    assert!(s["bus_table"]["note"].is_string());
    assert!(s["lane_marks"].as_array().unwrap().is_empty());
    assert!(s["capture_summary"]["said"].as_str().unwrap().starts_with("Capture: "));
    // where each panel is, what the start says, the group kept open the longest, the words of the tables' marks and tools
    assert_eq!(s["places"]["capture"], json!({"at": "drop", "of": "capture"}));
    assert_eq!(s["places"]["stats"], json!({"at": "under"}));
    assert_eq!(s["places"]["keys"], json!({"at": "settings", "of": "keys"}));
    assert_eq!(s["places"]["wave"], json!({"at": "middle"}));
    assert_eq!(s["start_said"], json!("Choose a device"));
    assert_eq!(s["capture_blocked"]["step"], json!("device"));
    let last: Vec<&str> = s["ribbon"][0]["groups"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|g| g["keep"] == json!(3))
        .map(|g| g["id"].as_str().unwrap())
        .collect();
    assert_eq!(last, ["go"]);
    assert_eq!(
        s["chan_table"]["mark_texts"][1],
        json!({"mark": "rise", "glyph": "↑", "name": "Rising edge"})
    );
    assert!(
        s["bus_table"]["tool_names"]
            .as_array()
            .unwrap()
            .contains(&json!(["in_list", "In the list"]))
            || s["bus_table"]["tool_names"][0][0] == json!("in_list")
    );
    // (what was there before is still there)
    assert!(s["quick"].is_array() && s["results"].is_object() && s.get("detail").is_some());

    // the screen's state changed by a command, as the desktop app's: the fields are those of the tab shown
    assert_eq!(c.apply_json(r#"{"Screen":{"Tab":"view"}}"#)["ok"], json!(true));
    assert_eq!(c.apply_json(r#"{"Screen":{"Fold":true}}"#)["ok"], json!(true));
    assert_eq!(
        c.apply_json(r#"{"Screen":{"Bottom":{"tool":"stats"}}}"#)["ok"],
        json!(true)
    );
    let s = state(&c);
    assert_eq!(
        s["screen"],
        json!({"tab": "view", "folded": true, "bottom": {"tool": "stats"}, "bottom_open": true, "card": false, "tools": ["stats"]})
    );
    assert!(s["fields"].as_array().unwrap().iter().any(|f| f["field"] == "radix"));
    // a text typed into a field is the command the core makes of it
    assert_eq!(c.typed("AnnLayers", "5")["ok"], json!(true));
    assert_eq!(c.s.layout.ann_layers, 5);
    assert_eq!(c.typed("AnnLayers", "many")["ok"], json!(false));

    // captured: the channels' rows with the device's lines, each lane's marks, the recording's facts
    let mut c = demo_captured();
    let s = state(&c);
    let rows = s["chan_table"]["rows"].as_array().unwrap();
    assert_eq!(rows.len(), 8);
    assert_eq!(rows[0]["key"], json!("D0"));
    let marks = s["lane_marks"].as_array().unwrap();
    assert_eq!(marks.len(), 8);
    assert_eq!(marks[1]["key"], json!("D1"));
    // (the device open has the line: its trigger's mark is on the label, none set)
    assert_eq!(marks[1]["trigger"], json!("none"));
    assert_eq!(marks[1]["glyph"], json!(""));
    assert_eq!(marks[1]["hide"], json!("Hide D1"));
    assert!(s["result_line"]["facts"].as_str().unwrap().contains("8 channels"));
    // a channel chosen: the tab shown stays, and its settings are the card's once it is opened at the label
    c.apply_json(r#"{"Choose":{"Channel":"D1"}}"#);
    let s = state(&c);
    assert_eq!(s["screen"]["tab"], json!("capture"));
    assert_eq!(s["chan_bulk"]["keys"], json!(["D1"]));
    assert_eq!(s["chan_card"], Value::Null);
    c.apply_json(r#"{"Screen":{"Card":true}}"#);
    let s = state(&c);
    assert_eq!(s["screen"]["card"], json!(true));
    assert_eq!(s["chan_card"]["keys"], json!(["D1"]));
    assert_eq!(s["chan_card"]["rows"][0]["id"], json!("basic"));
    let target = &s["chan_card"]["head"];
    assert_eq!(target["field"], json!("target"));
    assert_eq!(target["names"][0]["name"], json!("D1"));
    // "the next channel" is a command the core made
    let next = &target["actions"][1]["act"]["cmds"][0];
    assert_eq!(next, &json!({"PickChannels": {"keys": ["D2"]}}));
}

#[test]
fn what_fits_a_room_is_the_core_s_to_say() {
    let c = Core::new();
    let groups = json!([
        {"open": 100, "folded": 60}, {"open": 200, "folded": 60}, {"open": 150, "folded": 60},
        {"open": 80, "folded": 60, "keep": 1}
    ]);
    let ask = |room: f32| {
        c.fit(&json!({"band": {"groups": groups, "room": room, "gap": 10, "more": 30}}).to_string())["band"].clone()
    };
    assert_eq!(ask(600.0), json!(["open", "open", "open", "open"]));
    assert_eq!(ask(400.0), json!(["open", "folded", "folded", "open"]));
    assert_eq!(ask(250.0), json!(["folded", "folded", "over", "folded"]));
    // a phone's width: every group a button that opens a sheet
    let narrow = c.fit(&json!({"band": {"groups": groups, "narrow": true}}).to_string());
    assert_eq!(narrow["band"], json!(["folded", "folded", "folded", "folded"]));
    // the line of results: the facts go first, then the buses, the problems last
    let line = c.fit(
        &json!({"line": {"total": 520, "head": 200, "fixed": 150, "facts": 180, "problems": [90, 90],
            "buses": [100, 100, 100]}})
        .to_string(),
    );
    assert_eq!(
        line["line"],
        json!({"facts": false, "head_cut": null, "problems": [0], "buses": [], "hidden": 4})
    );
    assert_eq!(c.fit("nonsense")["ok"], json!(false));
}

#[test]
fn a_channel_s_label_has_its_grip_its_trigger_s_mark_and_its_eye() {
    let mut c = demo_captured();
    let (_, j) = frame(&mut c);
    let a = &j["areas"];
    let (pl, lt) = (a["plot_l"].as_f64().unwrap(), a["lanes_top"].as_f64().unwrap());
    // (the eye, the trigger's place, and the quiet mark that says the name is pressed for the settings)
    assert_eq!(a["label_r"].as_f64().unwrap(), pl - 62.0);
    let texts = j["texts"].as_array().unwrap();
    // the names up to the marks (clip 5); a line with no trigger set has no sign of it on its label
    assert!(texts.iter().any(|t| t[2] == json!("D0") && t[6] == json!(5)));
    assert_eq!(texts.iter().filter(|t| t[2] == json!("T")).count(), 0);
    let lane = |c: &mut Core, key: &str| {
        let scene = c.s.scene(wireskein_view::command::ViewId(1), 6.6).unwrap();
        let l = scene
            .lanes
            .iter()
            .find(|l| l.lane.label == key)
            .unwrap_or_else(|| panic!("{key}"));
        lt + (l.y + l.lane.height / 2.0) as f64
    };
    let press = |c: &mut Core, x: f64, y: f64| {
        c.pointer(1, &json!({"k": "down", "x": x, "y": y, "b": 0, "t": 0.0}).to_string());
        c.pointer(1, &json!({"k": "up", "x": x, "y": y, "b": 0, "t": 30.0}).to_string())
    };
    // under the pointer, its row shows where one is set, and the place says what it is
    let y = lane(&mut c, "D2");
    let r = c.pointer(1, &json!({"k": "move", "x": pl - 4.0 - 30.0, "y": y}).to_string());
    assert_eq!(r["tip"], json!("Trigger of D2: No trigger on this line"), "{r}");
    let (_, j) = frame(&mut c);
    assert_eq!(
        j["texts"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|t| t[2] == json!("T"))
            .count(),
        1
    );
    let r = c.pointer(1, &json!({"k": "move", "x": pl - 4.0 - 10.0, "y": y}).to_string());
    assert_eq!(r["tip"], json!("Hide D2"), "{r}");
    // (over the name: a press there opens the channel's card, and the pointer says a press does something)
    let r = c.pointer(1, &json!({"k": "move", "x": 30.0, "y": y}).to_string());
    assert_eq!(r, json!({"ok": true, "press": true}));
    // the trigger's mark pressed: the marks to choose from, each with the command it sends
    let r = press(&mut c, pl - 4.0 - 30.0, y);
    assert_eq!(r["trigger"]["line"], json!("D2"), "{r}");
    let marks = r["trigger"]["marks"].as_array().unwrap();
    assert!(marks.len() >= 3, "{marks:?}");
    assert_eq!(marks[0]["on"], json!(true));
    let rise = marks
        .iter()
        .find(|m| m["label"].as_str().unwrap().starts_with('↑'))
        .unwrap();
    assert_eq!(c.apply_json(&rise["cmd"].to_string())["ok"], json!(true));
    let s = state(&c);
    assert_eq!(s["lane_marks"][2]["trigger"], json!("rise"));
    assert_eq!(s["lane_marks"][2]["glyph"], json!("↑"));
    let (_, j) = frame(&mut c);
    assert!(j["texts"].as_array().unwrap().iter().any(|t| t[2] == json!("↑")));
    // the eye pressed: the lane hidden, its row of the table says so (and shows it again)
    let y = lane(&mut c, "D3");
    let r = press(&mut c, pl - 4.0 - 10.0, y);
    assert_eq!(r, json!({"ok": true}));
    let s = state(&c);
    let row = s["chan_table"]["rows"]
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["key"] == "D3")
        .unwrap();
    assert_eq!(row["shown"], json!(false));
    // the name pressed: neither (the channel is chosen and its card opens)
    let y = lane(&mut c, "D4");
    assert_eq!(press(&mut c, 40.0, y)["ok"], json!(true));
    let s = state(&c);
    assert_eq!(s["screen"]["card"], json!(true));
    assert_eq!(s["chan_card"]["keys"], json!(["D4"]));
    assert_eq!(
        s["chan_table"]["rows"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|r| r["shown"] == false)
            .count(),
        1
    );
    // the hidden lane is still there, a thin one of its name: its eye says what a press does now and brings it back
    assert_eq!(s["lane_marks"][3]["hidden"], json!(true));
    let scene = c.s.scene(wireskein_view::command::ViewId(1), 6.6).unwrap();
    let d3 = scene.lanes.iter().find(|l| l.lane.label == "D3").unwrap();
    assert!(d3.lane.thin && d3.lane.height == wireskein_view::layout::THIN_H);
    assert_eq!(d3.content, wireskein_view::scene::LaneContent::Thin);
    let (_, j) = frame(&mut c);
    assert!(j["texts"].as_array().unwrap().iter().any(|t| t[2] == json!("D3")));
    let y = lane(&mut c, "D3");
    let r = c.pointer(1, &json!({"k": "move", "x": pl - 4.0 - 10.0, "y": y}).to_string());
    assert_eq!(r["tip"], json!("Show D3"), "{r}");
    assert_eq!(press(&mut c, pl - 4.0 - 10.0, y), json!({"ok": true}));
    let s = state(&c);
    assert!(
        s["chan_table"]["rows"]
            .as_array()
            .unwrap()
            .iter()
            .all(|r| r["shown"] == true)
    );
    assert_eq!(s["lane_marks"][3]["hidden"], json!(false));
    // the thin lanes left out: the line of results says how many, with both ways back
    press(&mut c, pl - 4.0 - 10.0, y);
    assert_eq!(c.apply_json(r#"{"OmitHidden":true}"#)["ok"], json!(true));
    let s = state(&c);
    let notes = s["result_line"]["notes"].as_array().unwrap();
    let rows = notes.iter().find(|n| n["kind"] == "rows").expect("said");
    assert_eq!(rows["text"], json!("Hidden lanes left out: 1"));
    assert_eq!(rows["command"], json!("view.show_hidden"));
    assert!(
        notes
            .iter()
            .any(|n| n["kind"] == "rows_thin" && n["command"] == "view.hidden_out")
    );
    assert_eq!(s["layout"]["omit_hidden"], json!(true));
    assert_eq!(c.run_id("view.show_hidden")["ok"], json!(true));
    let s = state(&c);
    assert!(
        s["chan_table"]["rows"]
            .as_array()
            .unwrap()
            .iter()
            .all(|r| r["shown"] == true)
    );
    assert!(
        s["result_line"]["notes"]
            .as_array()
            .unwrap()
            .iter()
            .all(|n| n["kind"] != "rows")
    );
}

/// Lanes out of sight are in the frame (how many above and below, in words, the room they are shown in and where
/// the view is among them), and a press on what says so is `ScrollLanes` by its page.
#[test]
fn the_frame_says_the_lanes_out_of_sight() {
    let mut c = demo_captured();
    let (_, j) = frame(&mut c);
    let room = j["room"].as_f64().unwrap();
    assert!(room > 0.0);
    let m = &j["more"];
    assert_eq!(m["above"], json!(0));
    // (the frame's height decides whether all fit: both ways are the core's to say)
    let below = m["below"].as_u64().unwrap();
    if below == 0 {
        // all in sight: nothing to scroll, not by a pixel
        c.apply_json(&json!({"ScrollLanes": {"view": 1, "dy": 1e6, "room": room}}).to_string());
        assert_eq!(frame(&mut c).1["scroll"], json!(0.0));
        assert_eq!((m["below_text"].clone(), m["thumb"].clone()), (json!(""), Value::Null));
        // taller lanes: more than the view holds
        assert_eq!(c.apply_json(r#"{"SetLaneScale":{"scale":5.0}}"#)["ok"], json!(true));
    }
    let (_, j) = frame(&mut c);
    let m = j["more"].clone();
    let below = m["below"].as_u64().unwrap();
    assert!(below > 0, "{m}");
    assert_eq!(m["below_text"], json!(format!("▼ {below} more")));
    assert!(m["thumb"][0] == json!(0.0) && m["thumb"][1].as_f64().unwrap() < 1.0);
    let cmd = json!({"ScrollLanes": {"view": 1, "dy": m["page"], "room": room}});
    assert_eq!(c.apply_json(&cmd.to_string())["ok"], json!(true));
    let (_, j) = frame(&mut c);
    assert!(j["more"]["above"].as_u64().unwrap() > 0, "{}", j["more"]);
    assert!(j["scroll"].as_f64().unwrap() > 0.0);
}

/// A tab's name pressed is the core's (`ScreenCmd::Press`): folded, the band unfolds at it; the one shown folds it.
#[test]
fn a_tab_pressed_unfolds_or_folds_the_band() {
    let mut c = Core::new();
    let press = |c: &mut Core, tab: &str| {
        assert_eq!(
            c.apply_json(&json!({"Screen": {"Press": tab}}).to_string())["ok"],
            json!(true)
        );
        let s = state(c);
        (
            s["screen"]["tab"].as_str().unwrap().to_string(),
            s["screen"]["folded"] == true,
        )
    };
    assert_eq!(press(&mut c, "view"), ("view".to_string(), false));
    assert_eq!(press(&mut c, "view"), ("view".to_string(), true));
    assert_eq!(press(&mut c, "tools"), ("tools".to_string(), false));
    assert_eq!(press(&mut c, "capture"), ("capture".to_string(), false));
    assert_eq!(c.apply_json(r#"{"Screen":{"Fold":true}}"#)["ok"], json!(true));
    assert_eq!(c.apply_json(r#"{"Screen":{"Show":"analysis"}}"#)["ok"], json!(true));
    let s = state(&c);
    assert_eq!(
        s["screen"],
        json!({"tab": "analysis", "folded": false, "bottom": "results", "bottom_open": true, "card": false, "tools": []})
    );
}

/// Ranges and markers as the page is told them (docs/design.md §6.1): the markers' rows, the view narrowed (the
/// state's `shown`, the line of results' note with its command, the words on the overview), a marker hidden, a
/// range for a tab of its own as a file's bytes (taken once), a file per marker.
#[test]
fn ranges_and_markers_in_the_state() {
    let mut c = Core::new();
    // (a recording of a file: a made-up one has no lines to cut a range from)
    assert_eq!(
        c.open_bytes("mixed-1.wireskein", data("examples/mixed-1.wireskein"), 0)["ok"],
        json!(true)
    );
    let n = state(&c)["doc"]["n_ticks"].as_i64().unwrap();
    let (a, b) = (n * 3 / 10, n * 6 / 10);
    for (t, name) in [(a, "first"), (b, "second")] {
        let r = c.apply_json(&json!({"AddMarker": {"t": t, "name": name}}).to_string());
        assert_eq!(r["ok"], json!(true));
    }
    let s = state(&c);
    let rows = s["markers"].as_array().unwrap();
    assert_eq!(rows.len(), 2);
    let id = rows[0]["id"].clone();
    // a point's stretch reaches to the next marker
    assert_eq!(
        (&rows[0]["t"], &rows[0]["end"], &rows[0]["span"]),
        (&json!(a), &json!(b), &json!(false))
    );
    assert_eq!(s["shown"], Value::Null);
    // narrowed to it: the recording as it is, said in words with the way back
    assert_eq!(
        c.apply_json(&json!({"Narrow": {"Marker": id}}).to_string())["ok"],
        json!(true)
    );
    let s = state(&c);
    assert_eq!((&s["shown"]["t0"], &s["shown"]["t1"]), (&json!(a), &json!(b)));
    assert_eq!(s["doc"]["n_ticks"], json!(n));
    let notes = s["result_line"]["notes"].as_array().unwrap();
    let shown = notes.iter().find(|x| x["kind"] == json!("shown")).expect("the note");
    assert_eq!(shown["command"], json!("range.whole"));
    assert_eq!(shown["text"], s["shown"]["text"]);
    let (_, j) = frame(&mut c);
    assert!(
        j["texts"]
            .as_array()
            .unwrap()
            .iter()
            .any(|t| t[2] == s["shown"]["text"]),
        "the overview says the range in words"
    );
    assert_eq!(c.run_id("range.whole")["ok"], json!(true));
    assert_eq!(state(&c)["shown"], Value::Null);
    // hidden, not removed
    c.apply_json(&json!({"HideMarker": {"id": id, "hidden": true}}).to_string());
    let s = state(&c);
    assert_eq!(s["markers_hidden"], json!({"all": false, "n": 1}));
    assert_eq!(s["markers"].as_array().unwrap().len(), 2);
    assert_eq!(s["markers"][0]["hidden"], json!(true));
    c.apply_json("\"ShowMarkers\"");
    // a tab of its own: asked as a frontend's action, its bytes taken once
    assert!(c.take_tab_bytes(None).is_none());
    let r = c.apply_json(&json!({"OpenRangeTab": {"Marker": id}}).to_string());
    assert_eq!(r["ui"], json!("OpenRangeTab"), "{r}");
    let (name, bytes) = c.take_tab_bytes(Some("00".repeat(16))).unwrap().unwrap();
    assert!(name.ends_with(".wireskein") && bytes.starts_with(b"PK"), "{name}");
    assert!(c.take_tab_bytes(None).is_none());
    let mut tab = Core::new();
    assert_eq!(tab.open_bytes(&name, bytes, 0)["ok"], json!(true));
    assert_eq!(state(&tab)["doc"]["n_ticks"], json!(b - a));
    assert_eq!(state(&c)["doc"]["n_ticks"], json!(n));
    // a file per marker
    assert_eq!(c.marker_files(), 2);
    let (name, bytes) = c.marker_file_bytes(1, None).unwrap();
    assert!(
        name.ends_with("-second.wireskein") && bytes.starts_with(b"PK"),
        "{name}"
    );
}

/// What a results list shows is chosen in steps the state carries (`lists[].pick`, the core's `listpick`): the
/// buses as chips, the layers of the one chosen, the switch when there are candidates, each with its command; and
/// the chips a row has room for are the core's to say (`fit`'s `chips`).
#[test]
fn a_results_list_s_buses_and_layers_in_the_state() {
    let name = "mixed-1.wireskein";
    let bytes = data("examples/mixed-1.wireskein");
    let mut c = Core::new();
    assert_eq!(c.open_bytes(name, bytes.clone(), 0)["ok"], json!(true));
    // before the analysis there is nothing to choose
    assert_eq!(state(&c)["lists"][0]["pick"], json!(null));
    settle(&mut c, Some((name, &bytes)));
    let pick = |c: &Core| state(c)["lists"][0]["pick"].clone();
    let p = pick(&c);
    let buses = p["buses"].as_array().unwrap().clone();
    assert_eq!(buses.len(), 2, "{p}");
    // (no candidate beside the two: no switch)
    assert_eq!(p["sides"], json!([]));
    let on: Vec<&Value> = buses.iter().filter(|b| b["on"] == true).collect();
    assert_eq!(on.len(), 1);
    assert_eq!(on[0]["claim"], state(&c)["lists"][0]["claim"]);
    assert!(
        p["said"].as_str().unwrap().starts_with(on[0]["chip"].as_str().unwrap()),
        "{p}"
    );
    // another bus's chip: its command is the press
    let other = buses.iter().find(|b| b["on"] != true && b["sure"] == true).unwrap();
    assert_eq!(c.apply_json(&other["cmd"].to_string())["ok"], json!(true));
    let p = pick(&c);
    assert_eq!(state(&c)["lists"][0]["claim"], other["claim"]);
    let now = p["buses"]
        .as_array()
        .unwrap()
        .iter()
        .find(|b| b["on"] == true)
        .unwrap()
        .clone();
    assert_eq!(now["claim"], other["claim"]);
    // a layer's button, and the words of what is chosen
    let layers = p["layers"].as_array().unwrap().clone();
    assert!(
        layers.len() >= 2 && layers.iter().filter(|l| l["on"] == true).count() == 1,
        "{p}"
    );
    let l = layers.iter().find(|l| l["on"] != true).unwrap();
    assert_eq!(c.apply_json(&l["cmd"].to_string())["ok"], json!(true));
    let p = pick(&c);
    assert_eq!(state(&c)["lists"][0]["layer"], l["layer"]);
    assert_eq!(
        p["said"],
        json!(format!(
            "{} — {}",
            now["chip"].as_str().unwrap(),
            l["name"].as_str().unwrap()
        ))
    );
    // "next layer" is a command of the catalogue
    assert_eq!(c.run_id("list.layer_next")["ok"], json!(true));
    assert_ne!(state(&c)["lists"][0]["layer"], l["layer"]);
    // the switch, when the analysis has candidates beside what it is sure of
    if let Some(side) = p["sides"].as_array().unwrap().iter().find(|s| s["on"] != true) {
        assert_eq!(c.apply_json(&side["cmd"].to_string())["ok"], json!(true));
        assert_eq!(pick(&c)["sure"], side["sure"]);
    }
    // the chips a row holds: those that fit beside "N more", the one chosen always
    let fit =
        c.fit(&json!({"chips": {"room": 300, "chips": [100, 100, 100, 100, 100], "more": 60, "on": 4}}).to_string());
    assert_eq!(fit["chips"], json!({"shown": [0, 4], "more": 3}));
    let fit =
        c.fit(&json!({"chips": {"room": 500, "chips": [100, 100, 100, 100, 100], "more": 60, "on": null}}).to_string());
    assert_eq!(fit["chips"], json!({"shown": [0, 1, 2, 3, 4], "more": 0}));
}

/// Where the readings took their bits is in the frame (`reads`): nothing with the whole recording in view (the
/// marks have no room), each clock's marks once zoomed in, drawn as arrows (more shapes), and none when turned off.
#[test]
fn the_frame_says_where_the_bits_were_read() {
    let name = "mixed-1.wireskein";
    let bytes = data("examples/mixed-1.wireskein");
    let mut c = Core::new();
    assert_eq!(c.open_bytes(name, bytes.clone(), 0)["ok"], json!(true));
    settle(&mut c, Some((name, &bytes)));
    let (_, j) = frame(&mut c);
    assert_eq!(j["reads"], json!([]));
    // zoomed on the I2C bus's first clocks
    let (i2c, t) = {
        let a = c.s.analysis().unwrap();
        let i = a.claims.iter().position(|x| x.protocol == "i2c").unwrap();
        (i, a.claims[i].reads.as_ref().expect("I2C's bits").t.clone())
    };
    let pitch = (t[8] - t[0]) as f64 / 8.0;
    let vp = json!({"SetViewport": {"t0": t[0] as f64 - 2.0 * pitch, "tpp": pitch / 40.0, "width": 1000.0}});
    assert_eq!(c.apply_json(&vp.to_string())["ok"], json!(true));
    let (inst_on, j) = frame(&mut c);
    let r = j["reads"]
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["claim"] == json!(i2c))
        .expect("I2C's marks")
        .clone();
    assert_eq!(r["rise"], json!(true));
    assert!(r["n"].as_u64().unwrap() >= 9, "{r}");
    assert!(r["said"].as_str().unwrap().starts_with("Read here: "), "{r}");
    let a = &j["areas"];
    assert!(r["x"].as_f64().unwrap() >= a["plot_l"].as_f64().unwrap());
    assert!(r["y"].as_f64().unwrap() > a["lanes_top"].as_f64().unwrap());
    // the pointer on the first mark: what was read there, a line of what is said
    let ev = json!({"k": "move", "x": r["x"], "y": r["y"], "t": 0.0}).to_string();
    c.pointer(1, &ev);
    let (_, jp) = frame(&mut c);
    let said = r["said"].as_str().unwrap();
    assert!(
        jp["texts"]
            .as_array()
            .unwrap()
            .iter()
            .any(|t| t[2].as_str().is_some_and(|s| s.lines().any(|l| l == said))),
        "{said} not said"
    );
    // turned off: none in the frame, fewer shapes drawn
    assert_eq!(c.run_id("view.read_marks")["ok"], json!(true));
    assert_eq!(state(&c)["layout"]["read_marks_off"], json!(true));
    let (inst_off, j) = frame(&mut c);
    assert_eq!(j["reads"], json!([]));
    assert!(inst_off.len() < inst_on.len(), "{} {}", inst_off.len(), inst_on.len());
    assert_eq!(c.run_id("view.read_marks")["ok"], json!(true));
    assert!(state(&c)["layout"].get("read_marks_off").is_none());
}

/// With the page's USB there (`give_usb`) a listing and an OEP probe's tasks are held to be run apart from the core
/// (they wait on the browser), one at a time, the core answering meanwhile; the demo's stay as they were: done in
/// place.
#[test]
fn a_probe_s_tasks_run_apart_and_the_demo_s_in_place() {
    use std::sync::Arc;
    use wireskein_oep::browser::{Inlet, Link, Page, WebProbe};
    struct Given;
    impl Page for Given {
        fn list(&self) -> wireskein_oep::Result<Vec<WebProbe>> {
            Ok(vec![WebProbe {
                serial: "30EDA0123456".into(),
                product: Some("a probe".into()),
                vid: 0x1209,
                pid: 0x4F45,
            }])
        }
        fn open(&self, _: &str, _: Inlet) -> wireskein_oep::Result<Box<dyn Link>> {
            Err(wireskein_oep::Error::Io("unplugged".into()))
        }
    }
    let capture =
        |c: &mut Core, what: serde_json::Value| c.apply_json(&serde_json::json!({ "Capture": what }).to_string());
    let sources = |c: &Core| -> Vec<String> { c.s.capture.devices.iter().map(|d| d.source.clone()).collect() };
    let mut c = Core::new();
    assert!(!c.capture_held() && !c.busy());
    c.give_usb(Arc::new(Given));
    assert!(
        c.capture_held() && c.capture_apart(),
        "the listing waits on the browser"
    );
    let mut t = c.take_held().unwrap();
    assert!(
        !c.capture_held() && c.busy(),
        "one task at a time, and the core says it goes on"
    );
    // (a press meanwhile is taken, its task after this one)
    capture(&mut c, serde_json::json!({"OpenDevice": "oep:oep://30eda0123456"}));
    assert!(!c.capture_held());
    t.run();
    c.finish_held(t);
    let all = sources(&c);
    assert!(all.contains(&"oep:oep://30eda0123456".to_string()), "{all:?}");
    assert!(all.iter().any(|s| s.starts_with("demo:")), "{all:?}");
    assert!(c.capture_held() && c.capture_apart(), "the probe opened, apart too");
    let mut t = c.take_held().unwrap();
    t.run();
    c.finish_held(t);
    let e = c.s.capture.open_error.clone().unwrap();
    assert!(e.contains("unplugged"), "{e}");
    // one whose call never came back is ended as failed, and the next goes on
    capture(&mut c, serde_json::json!({"OpenDevice": "oep:oep://30eda0123456"}));
    assert!(c.capture_held());
    let lost = c.take_held().unwrap();
    c.lost_held("unreachable");
    drop(lost);
    let e = c.s.capture.open_error.clone().unwrap();
    assert!(e.contains("unreachable"), "{e}");
    assert!(!c.busy(), "nothing left running");
    assert!(!c.busy());
    // the demo: opened in place, its capture run by the core
    capture(&mut c, serde_json::json!("TryDemo"));
    assert!(c.capture_held() && !c.capture_apart());
    assert!(c.run_capture(), "its recording opened");
}

/// The first save of a recording with no place yet: its file given; put where the user says, the next goes back there
/// under its name there; let go, it is unsaved again. A cut, held in memory, is given as a file as well, and so are the
/// lines of another format's file with what was added.
#[test]
fn a_first_save_goes_where_the_user_says_and_a_cut_is_given_too() {
    let mut c = Core::new();
    let mark = |c: &mut Core, t: i64| {
        let m = json!({"AddMarker": {"t": t, "name": "here"}});
        assert_eq!(c.apply_json(&m.to_string()), json!({"ok": true}));
    };
    assert_eq!(
        c.open_bytes("c.wireskein", data("i2c_bench/x035_100k/c0001.wireskein"), 0),
        json!({"ok": true})
    );
    mark(&mut c, 100);
    let r = c.run_id("app.save");
    assert_eq!(
        (&r["file"]["name"], &r["file"]["origin"]),
        (&json!("c.wireskein"), &Value::Null)
    );
    assert!(c.take_file().is_some() && state(&c)["unsaved"].is_null());
    // the dialog closed without a place
    assert_eq!(c.apply_json(r#"{"SavedTo": {"origin": null}}"#), json!({"ok": true}));
    assert_eq!(state(&c)["unsaved"]["markers"], json!(true));
    // put at a place, under another name
    c.run_id("app.save");
    let placed = json!({"SavedTo": {"origin": "file:1/mine.wireskein", "name": "mine.wireskein"}});
    assert_eq!(c.apply_json(&placed.to_string()), json!({"ok": true}));
    let s = state(&c);
    assert_eq!(
        (&s["doc"]["title"], &s["unsaved"]),
        (&json!("mine.wireskein"), &Value::Null)
    );
    mark(&mut c, 200);
    let r = c.run_id("app.save");
    assert_eq!(
        (&r["file"]["name"], &r["file"]["origin"]),
        (&json!("mine.wireskein"), &json!("file:1/mine.wireskein"))
    );

    // a cut of it: a recording of its own, in no file; asked about, its save is a file of what is left
    c.apply_json(r#"{"SelectRange": {"t0": 0, "t1": 1000}}"#);
    assert_eq!(c.apply_json("\"CropToRange\"")["ok"], json!(true));
    let s = state(&c);
    assert_eq!(
        (&s["unsaved"]["capture"], &s["doc"]["origin"]),
        (&json!(true), &Value::Null)
    );
    assert_eq!(c.apply_json("\"Close\""), json!({"ok": true}));
    let r = c.apply_json(r#"{"Unsaved": {"Save": {"path": null}}}"#);
    assert_eq!(r["file"]["origin"], Value::Null, "{r}");
    let cut = c.take_file().expect("the cut's file");
    let d = wireskein_view::document::Document::from_bytes("cut", cut, 0).unwrap();
    assert_eq!((d.n_ticks, d.markers.len()), (1000, 2));
}

/// A run's folder dropped on the page: its run.json gives the captures, it is verified there from the files alone
/// (what `wireskein verify` says of the directory), and the report is the run's.
#[test]
fn a_runs_folder_is_opened_and_verified_from_its_files() {
    struct Held(&'static str);
    impl wireskein_verify::files::Files for Held {
        fn name(&self) -> String {
            self.0.into()
        }
        fn run_json(&self) -> Result<String, String> {
            Ok(String::from_utf8(data(&format!("i2c_bench/{}/run.json", self.0))).unwrap())
        }
        fn capture(&self, file: &str) -> Result<wireskein_io::Capture, String> {
            wireskein_io::read_bytes(&data(&format!("i2c_bench/{}/{file}", self.0)))
        }
    }
    let run = Held("x035_100k");
    let mut c = Core::new();
    let text = wireskein_verify::files::Files::run_json(&run).unwrap();
    let open = json!({"OpenRunText": {"dir": "x035_100k", "run_json": text}});
    assert_eq!(c.apply_json(&open.to_string()), json!({"ok": true}));
    let captures = state(&c)["run"]["captures"].clone();
    assert_eq!(captures, json!(["c0001.wireskein"]));
    let bytes = data("i2c_bench/x035_100k/c0001.wireskein");
    assert_eq!(c.open_run_capture_bytes(0, bytes, None, ""), json!({"ok": true}));

    let mut calls = vec![];
    let report = wireskein_view_wasm::verify::run_report(&run, vec![], |phase, done, total| {
        calls.push((phase.to_string(), done, total));
        true
    });
    // (told how far it is: judged, then placed, each to its end)
    let judged: Vec<_> = calls.iter().filter(|c| c.0 == "judge").collect();
    assert!(
        judged.len() > 1 && judged.last().is_some_and(|c| c.1 == c.2),
        "{calls:?}"
    );
    assert!(calls.last().is_some_and(|c| c.0 == "place" && c.1 == c.2), "{calls:?}");
    let report: Value = serde_json::from_str(&report.dumps()).unwrap();
    let given = json!({"RunVerified": {"dir": "x035_100k", "sections": report["sections"],
                       "report": {"results": report["results"], "summary": report["summary"]}}});
    assert_eq!(c.apply_json(&given.to_string()), json!({"ok": true}));
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/data/i2c_bench/x035_100k");
    let whole = wireskein_verify::verify(&dir).unwrap();
    let s = state(&c);
    assert_eq!(s["run"]["verified"], json!(true));
    assert_eq!(s["run"]["summary"], json!(wireskein_verify::summary_line(&whole)));
    assert_eq!(
        s["run"]["results"].as_array().unwrap().len(),
        whole.get("results").list().len()
    );
    assert!(
        s["run"]["sections"]
            .as_array()
            .unwrap()
            .iter()
            .any(|x| x["file"] == "c0001.wireskein")
    );

    // stopped, or no run at all: said, not a report
    let r = wireskein_view_wasm::verify::run_report(&run, vec![], |_, _, _| false);
    assert_eq!(r.dumps(), r#"{"error":"cancelled"}"#);
    let bad = json!({"OpenRunText": {"dir": "notes", "run_json": "hello"}});
    assert!(
        c.apply_json(&bad.to_string())["error"]
            .as_str()
            .unwrap()
            .contains("notes/run.json")
    );
}

/// Recordings captured together opened from their bytes: told by what their files hold, one under the other, each
/// analyzed on its own bytes, its buses hidden one by one, put away.
#[test]
fn recordings_captured_together() {
    use wireskein_io::alignment as al;
    let main = data("examples/mixed-1.wireskein");
    let other = data("examples/mixed-0.wireskein");
    let id = al::laid_bytes("run.wireskein", &main).unwrap().id;
    let mut entry = wireskein_io::j::J::dict();
    entry.set("offset_ticks", 5.0);
    entry.set("scale", 1.0);
    let doc = al::text(&al::with(None, "run.wireskein", &id, &entry));
    let put = |b: &[u8], name: &str| {
        wireskein_io::markers::put_bytes(b, name, wireskein_io::markers::ALIGNMENT, doc.as_bytes()).unwrap()
    };
    let laid = put(&other, "current.wireskein");
    let files = [
        al::laid_bytes("current.wireskein", &laid),
        al::laid_bytes("x.csv", b"Time,A\n0,1\n"),
        al::laid_bytes("run.wireskein", &main),
    ];
    assert_eq!(al::sets(&files), [vec![2, 0], vec![1]]);

    let mut c = Core::new();
    c.open_bytes("run.wireskein", main.clone(), 0);
    settle(&mut c, Some(("run.wireskein", &main)));
    let mine = state(&c)["claims"]["claims"].clone();
    // (one that is not aligned to it is not one of them)
    assert_eq!(
        c.open_beside_bytes("alone.wireskein", other.clone(), "")["ok"],
        json!(false)
    );
    assert_eq!(
        c.open_beside_bytes("current.wireskein", laid.clone(), "file:2/current.wireskein")["ok"],
        json!(true)
    );
    let st = state(&c);
    assert_eq!(
        (&st["beside"][0]["of"], &st["beside"][0]["claims"]),
        (&json!(1), &Value::Null)
    );
    assert_eq!(st["reference"], Value::Null);
    let g = c.other_generations();
    assert_eq!((g.len(), c.other_bytes(g[0]).unwrap().1.len()), (1, laid.len()));
    settle(&mut c, None);
    let st = state(&c);
    assert_eq!(st["claims"]["claims"], mine);
    let mut alone = Core::new();
    alone.open_bytes("current.wireskein", laid.clone(), 0);
    settle(&mut alone, Some(("current.wireskein", &laid)));
    let titles = |v: &Value| -> Vec<Value> { v.as_array().unwrap().iter().map(|c| c["title"].clone()).collect() };
    let theirs = &st["beside"][0]["claims"]["claims"];
    assert_eq!(titles(theirs), titles(&state(&alone)["claims"]["claims"]));
    let r = c.apply_json("{\"HideBesideClaim\": {\"of\": 1, \"claim\": 0, \"hidden\": true}}");
    assert_eq!(r["ok"], json!(true), "{r}");
    assert_eq!(state(&c)["beside"][0]["claims"]["claims"][0]["hidden"], json!(true));

    // moved by hand: saved with the recording, each a file to keep where it came from
    assert_eq!(state(&c)["unsaved"], Value::Null);
    let r = c.apply_json("{\"ShiftBeside\": {\"of\": 1, \"seconds\": 0.001}}");
    assert_eq!(r["ok"], json!(true), "{r}");
    assert_eq!(state(&c)["unsaved"]["moved"], json!(true));
    let r = c.apply_json("\"SaveMarkers\"");
    assert_eq!(r["file"]["name"], json!("run.wireskein"), "{r}");
    assert!(c.take_file().is_some());
    let r = c.take_delivery().unwrap();
    assert_eq!(
        r["file"],
        json!({"name": "current.wireskein", "mime": "application/zip", "origin": "file:2/current.wireskein",
               "overwrite": false})
    );
    let kept = c.take_file().unwrap().to_vec();
    assert!(c.take_delivery().is_none());
    assert_eq!(state(&c)["unsaved"], Value::Null);
    let offset = |bytes: &[u8]| {
        let at = wireskein_io::wsk::entry(bytes, wireskein_io::markers::ALIGNMENT).unwrap();
        let at: Value = serde_json::from_slice(&at).unwrap();
        at["files"]["run.wireskein"]["offset_ticks"].as_f64().unwrap()
    };
    assert_eq!(offset(&laid), 5.0);
    assert!(offset(&kept) > 5.0);
    // (one another tool changed meanwhile: said, for the page to give it as a download)
    let r = c.apply_json("{\"SaveRefused\": {\"origin\": \"file:2/current.wireskein\"}}");
    assert!(r["error"].as_str().unwrap().contains("current.wireskein"), "{r}");
    assert_eq!(state(&c)["confirm"], Value::Null);

    assert_eq!(c.apply_json("{\"CloseBeside\": {\"of\": 1}}")["ok"], json!(true));
    assert_eq!(state(&c)["beside"], json!([]));
    assert!(c.other_generations().is_empty());
}
