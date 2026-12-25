//! Files with something wrong in them (`wrong/mod.rs` of wireskein-io) opened as the page opens them: refused with
//! words, or shown, read by the analysis and saved again. Nothing in a file may end the core or keep it busy.

#[path = "../../wireskein-io/tests/wrong/mod.rs"]
mod wrong;

use serde_json::Value;
use wireskein_view_wasm::core::{Core, Engine, EngineChange};

/// Everything the screen shows of it, drawn and listed.
fn look(c: &mut Core) {
    let views: Vec<u32> = c.s.views.iter().map(|v| v.id.0).collect();
    for v in views {
        let inst = c.frame(v, 900.0, 560.0, 6.6, 0.016);
        if let Some(k) = inst.iter().position(|x| !x.is_finite()) {
            panic!("view {v}: a shape at {} (number {k} of {})", inst[k], inst.len());
        }
    }
    let s = c.state();
    for l in s["lists"].as_array().into_iter().flatten() {
        if let Some(id) = l["id"].as_u64() {
            c.list(id as u32, 0, 30);
        }
    }
    c.events(0.0);
}

#[test]
fn a_file_with_something_wrong_is_refused_or_shown() {
    let opened = std::panic::AssertUnwindSafe(std::sync::atomic::AtomicUsize::new(0));
    let count = &opened;
    wrong::each(wrong::seeds(0..500), move |name, bytes| {
        let mut c = Core::new();
        let mut engine = Engine::new();
        let o = c.open_bytes(name, bytes.to_vec(), 0);
        look(&mut c);
        if o["ok"] != true {
            assert!(o["error"].as_str().is_some_and(|e| !e.is_empty()), "{o}");
            return;
        }
        count.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        for _ in 0..10_000 {
            if let EngineChange::Bytes(n, b) = c.engine_change() {
                engine.set_bytes(&n, b.to_vec());
            }
            while let Some(j) = c.take_remote() {
                let doc = engine.run(j["part"].as_u64().unwrap() as usize, &j["request"].to_string());
                assert!(serde_json::from_str::<Value>(&doc).is_ok());
                c.finish_remote(j["id"].as_u64().unwrap(), &doc);
            }
            if !c.step(1000) && !c.busy() {
                break;
            }
        }
        assert!(!c.busy(), "the work never ended");
        look(&mut c);
    });
    eprintln!("{} opened", opened.load(std::sync::atomic::Ordering::Relaxed));
}
