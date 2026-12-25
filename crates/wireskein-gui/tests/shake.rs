//! The desktop app's screen worked at random, without a window: whatever is on it pressed, dragged, typed into and
//! scrolled in any order, over a few recordings. Nothing of it may end the app, leave it at work for ever, draw two
//! things under one name (egui's red words) or something at no place (a number that is none).
//!
//! What one does is made from a seed, so a run that fails is the same run again; its steps are cut down to those it
//! needs and printed. `WSK_SHAKE=FROM..TO` runs those seeds, longer ones (default: a few short ones);
//! `WSK_SHAKE_STEPS='["what is open", [steps]]'` those steps. A step that takes over a minute ends the test, with the
//! steps up to it (a run of its own would tell no more: it is not cut down).
//! The commands themselves in any order: crates/wireskein-view-wasm/tests/shake.rs.
//!
//! The app is run in a process of its own (`inside`), in a new empty directory that is its home too, with no program
//! to be found: a file it saves goes there, and nothing of whoever runs the test is read, written or started.

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use eframe::egui::{self, Event, Key, Modifiers, PointerButton, Pos2, Rect, accesskit::Role, pos2, vec2};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::{Value, json};
use wireskein_gui::App;
use wireskein_gui::args::Args;
use wireskein_view::capture::CaptureCmd;
use wireskein_view::command::Command;

/// Steps that ended the app once, or this test: what was open, then the steps.
const FOUND: &[(&str, &str)] = &[
    // a channel's color pressed: a character no font had
    (
        "synth",
        r#"[{"press": ["Button", "A0: 押すとこのチャンネルの設定が開きます", 0]}, {"press": ["ColorWell", "色", 0]}]"#,
    ),
];

/// What is open: a recording of voltages alone, one of buses, one of text, a made-up one, and nothing (the start
/// screen, with the demo device).
const OPEN: [&str; 5] = [
    "analog/i2c_voltages.wireskein",
    "examples/mixed-0.wireskein",
    "rs485_truth/rs485_A_blocks.wireskein",
    "synth",
    "",
];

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
    fn one_in(&mut self, n: usize) -> bool {
        self.below(n) == 0
    }
    fn unit(&mut self) -> f32 {
        (self.next() >> 40) as f32 / (1u64 << 24) as f32
    }
    fn of<T: Clone>(&mut self, xs: &[T]) -> T {
        xs[self.below(xs.len())].clone()
    }
}

/// What can be pressed: a control on the screen, by its role and name (`nth` of those alike) and where it is.
struct Control {
    role: Role,
    name: String,
    nth: usize,
    rect: Rect,
}

const ROLES: [Role; 11] = [
    Role::Button,
    Role::CheckBox,
    Role::RadioButton,
    Role::ComboBox,
    Role::Tab,
    Role::Link,
    Role::Slider,
    Role::SpinButton,
    Role::TextInput,
    Role::MultilineTextInput,
    Role::ColorWell,
];

type App_ = Harness<'static, App>;

fn controls(h: &App_) -> Vec<Control> {
    let screen = Rect::from_min_size(
        Pos2::ZERO,
        h.input().screen_rect.map_or(vec2(1366.0, 768.0), |r| r.size()),
    );
    let mut alike: BTreeMap<(String, String), usize> = BTreeMap::new();
    let mut out = vec![];
    for role in ROLES {
        for n in h.query_all_by_role(role) {
            let a = n.accesskit_node();
            if a.is_disabled() {
                continue;
            }
            let name = a.label().unwrap_or_default();
            let k = alike.entry((format!("{role:?}"), name.clone())).or_default();
            let nth = *k;
            *k += 1;
            let rect = n.rect().intersect(screen);
            if rect.is_positive() {
                out.push(Control { role, name, nth, rect });
            }
        }
    }
    out
}

const TYPED: [&str; 20] = [
    "0",
    "-1",
    "1",
    "10k",
    "3.3V",
    "1e300",
    "-1e300",
    "nan",
    "inf",
    "99999999999999999999",
    "0x1f",
    "D0 & D1",
    "((",
    "\"",
    "あ",
    "\\n",
    "10 ms",
    "1/0",
    "a\tb",
    "*",
];

const KEYS: [Key; 40] = [
    Key::Escape,
    Key::Enter,
    Key::Tab,
    Key::Space,
    Key::Delete,
    Key::Backspace,
    Key::ArrowLeft,
    Key::ArrowRight,
    Key::ArrowUp,
    Key::ArrowDown,
    Key::Home,
    Key::End,
    Key::PageUp,
    Key::PageDown,
    Key::Plus,
    Key::Minus,
    Key::Equals,
    Key::Num0,
    Key::Num1,
    Key::Num2,
    Key::A,
    Key::B,
    Key::C,
    Key::D,
    Key::E,
    Key::F,
    Key::G,
    Key::K,
    Key::L,
    Key::M,
    Key::N,
    Key::P,
    Key::R,
    Key::S,
    Key::T,
    Key::W,
    Key::X,
    Key::Z,
    Key::F1,
    Key::Comma,
];

/// The next thing done, as a value (kept, cut down and printed).
fn next(r: &mut Rng, h: &App_) -> Value {
    let size = h.input().screen_rect.map_or(vec2(1366.0, 768.0), |r| r.size());
    let at = |r: &mut Rng| json!([(r.unit() * size.x).round(), (r.unit() * size.y).round()]);
    let mods = |r: &mut Rng| match r.below(8) {
        0 => "ctrl",
        1 => "shift",
        2 => "alt",
        _ => "",
    };
    match r.below(20) {
        0..=11 => {
            let c = controls(h);
            if c.is_empty() {
                return json!({"wait": 1});
            }
            // (those last on the list are in what is open on top: a menu, a window that asks)
            let c = if r.one_in(3) {
                &c[c.len() - c.len().min(12)..]
            } else {
                &c[..]
            };
            let c = &c[r.below(c.len())];
            PRESSED.with(|p| *p.borrow_mut().entry(format!("{:?} {}", c.role, c.name)).or_default() += 1);
            let how = match r.below(12) {
                0 => "second",
                1 => "twice",
                2 => "drag",
                _ => "press",
            };
            let mut s = json!({how: [format!("{:?}", c.role), c.name, c.nth]});
            if how == "drag" {
                s["by"] = json!([(r.unit() * 400.0 - 200.0).round(), (r.unit() * 200.0 - 100.0).round()]);
            }
            // (what is typed goes into the box just pressed)
            if matches!(c.role, Role::TextInput | Role::MultilineTextInput | Role::SpinButton) && how != "drag" {
                s["type"] = json!(r.of(&TYPED));
                s["enter"] = json!(!r.one_in(4));
            }
            s
        }
        12 | 13 => {
            let how = r.of(&["press", "press", "second", "twice"]);
            json!({"at": at(r), "how": how, "mods": mods(r)})
        }
        14 => {
            let (a, b) = (at(r), at(r));
            json!({"from": a, "to": b, "mods": mods(r)})
        }
        15 | 16 => {
            let by = r.of(&[-900.0, -120.0, -30.0, 30.0, 120.0, 900.0]);
            let by = if r.one_in(4) { [by, 0.0] } else { [0.0, by] };
            json!({"wheel": by, "at": at(r), "mods": mods(r)})
        }
        17 | 18 => json!({"key": r.below(KEYS.len()), "name": "", "mods": mods(r)}),
        _ => match r.below(3) {
            0 => json!({"wait": 1 + r.below(30)}),
            1 => json!({"type": r.of(&TYPED), "enter": r.one_in(2)}),
            _ => {
                let (w, hh) = r.of(&[
                    (1366.0, 768.0),
                    (1920.0, 1080.0),
                    (900.0, 600.0),
                    (640.0, 400.0),
                    (320.0, 240.0),
                ]);
                json!({"size": [w, hh]})
            }
        },
    }
}

/// A shape drawn at a place that is one, and not egui's red words on two things under one name.
fn drawn(s: &egui::Shape) {
    match s {
        egui::Shape::Vec(all) => all.iter().for_each(drawn),
        egui::Shape::Text(t) => {
            let text = t.galley.text();
            assert!(t.pos.is_finite(), "words at no place: {text:?} at {:?}", t.pos);
            assert!(
                !(text.contains(" use of ") && text.contains(" ID ")),
                "two things under one name: {text} at {:?}",
                t.pos
            );
        }
        s => {
            if s.visual_bounding_rect().any_nan() {
                let what: String = format!("{s:?}").chars().take(300).collect();
                panic!("drawn at no place: {what}");
            }
        }
    }
}

/// The app at work, with what is done to it.
struct Run {
    h: App_,
}

/// What is being done: what was open, the steps up to this one and since when it goes on.
static DOING: Mutex<Option<(String, Vec<Value>, Instant)>> = Mutex::new(None);
/// The slowest steps: their time, what was open and the step.
static SLOW: Mutex<Vec<(Duration, String)>> = Mutex::new(vec![]);

/// The steps told when one goes on for over a minute, and the end of it all.
fn watch() {
    std::thread::spawn(|| {
        loop {
            std::thread::sleep(Duration::from_secs(1));
            let d = DOING.lock().unwrap();
            if let Some((open, steps, since)) = d.as_ref()
                && since.elapsed() > Duration::from_secs(60)
            {
                eprintln!(
                    "FAILED the last of these goes on for over a minute:\n  {}",
                    json!([open, steps])
                );
                // (its stack is seen in a debugger)
                std::process::abort();
            }
        }
    });
}

impl Run {
    fn new(open: &str) -> Run {
        *DOING.lock().unwrap() = Some((open.into(), vec![], Instant::now()));
        let mut args = Args {
            lines: 4,
            size: (1366.0, 768.0),
            no_config: true,
            lang: Some(if open.len().is_multiple_of(2) { "en" } else { "ja" }.into()),
            ..Default::default()
        };
        match open {
            "" => {}
            "synth" => args.synth = Some(20_000),
            f => {
                // a copy: what is saved goes back into it
                let from = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/data").join(f);
                let to = PathBuf::from(from.file_name().unwrap());
                std::fs::copy(&from, &to).unwrap_or_else(|e| panic!("{}: {e}", from.display()));
                args.file = Some(to);
            }
        }
        let mut app = App::headless(args);
        // (a stream goes on until it is stopped, and here it is taken within a frame: ended by a small memory)
        app.s.capture.room = Some(Arc::new(|| {
            wireskein_capture::room::Room::with(|| None, || Some(1 << 20))
        }));
        let h = Harness::builder()
            .with_size(vec2(1366.0, 768.0))
            .with_max_steps(10_000)
            .with_accessibility_check(false)
            .build_ui_state(|ui, app: &mut App| app.frame(ui), app);
        Run { h }
    }

    fn frame(&mut self, events: Vec<Event>) {
        self.h.input_mut().events.extend(events);
        self.h.step();
        self.look();
    }

    /// What was drawn: nothing at a place that is none, no two things under one name.
    fn look(&self) {
        for s in &self.h.output().shapes {
            drawn(&s.shape);
        }
    }

    fn pointer(&mut self, p: Pos2, down: bool, button: PointerButton, modifiers: Modifiers) {
        self.frame(vec![Event::PointerButton {
            pos: p,
            button,
            pressed: down,
            modifiers,
        }]);
    }

    fn step(&mut self, s: &Value) {
        let t = Instant::now();
        let mut open = String::new();
        if let Some(d) = DOING.lock().unwrap().as_mut() {
            open = d.0.clone();
            d.1.push(s.clone());
            d.2 = t;
        }
        // (the demo device at its tens of MS/s is more than a build without optimisation makes in a minute, and its
        // counter, 16 lines that never rest, more than it reads in one)
        let c = &mut self.h.state_mut().s;
        let most = match c.capture.settings.source.as_str() {
            x if x.starts_with("demo:counter") => 20_000,
            x if x.starts_with("demo:") => 2_000_000,
            _ => u64::MAX,
        };
        if c.capture.settings.rate_hz > most {
            let _ = c.apply(Command::Capture(CaptureCmd::SetRate(most)));
        }
        self.act(s);
        let mut slow = SLOW.lock().unwrap();
        slow.push((t.elapsed(), format!("{open:?} {s}")));
        slow.sort_by_key(|x| std::cmp::Reverse(x.0));
        slow.truncate(12);
    }

    fn act(&mut self, s: &Value) {
        let mods = match s["mods"].as_str() {
            Some("ctrl") => Modifiers {
                ctrl: true,
                command: true,
                ..Default::default()
            },
            Some("shift") => Modifiers::SHIFT,
            Some("alt") => Modifiers::ALT,
            _ => Modifiers::NONE,
        };
        let two = |v: &Value| Some((v.get(0)?.as_f64()? as f32, v.get(1)?.as_f64()? as f32));
        self.frame(vec![Event::ModifiersChanged(mods)]);
        // where: a control by its name, else a place
        let named = ["press", "second", "twice", "drag"]
            .into_iter()
            .find_map(|how| Some((how, s.get(how)?.as_array()?)));
        let (at, how) = match named {
            Some((how, c)) => {
                let (role, name, nth) = (c[0].as_str().unwrap(), c[1].as_str().unwrap(), c[2].as_u64().unwrap());
                let found = controls(&self.h)
                    .into_iter()
                    .find(|c| format!("{:?}", c.role) == role && c.name == name && c.nth as u64 == nth);
                match found {
                    Some(c) => (Some(c.rect.center()), how),
                    None => (None, how),
                }
            }
            None => (two(&s["at"]).map(|(x, y)| pos2(x, y)), s["how"].as_str().unwrap_or("")),
        };
        if let Some(p) = at {
            self.frame(vec![Event::PointerMoved(p)]);
            match how {
                "press" | "second" | "twice" => {
                    let b = if how == "second" {
                        PointerButton::Secondary
                    } else {
                        PointerButton::Primary
                    };
                    for _ in 0..if how == "twice" { 2 } else { 1 } {
                        self.pointer(p, true, b, mods);
                        self.pointer(p, false, b, mods);
                    }
                }
                "drag" => {
                    let (dx, dy) = two(&s["by"]).unwrap_or((40.0, 0.0));
                    self.drag(p, p + vec2(dx, dy), mods);
                }
                _ => {}
            }
        } else if let (Some((ax, ay)), Some((bx, by))) = (two(&s["from"]), two(&s["to"])) {
            self.drag(pos2(ax, ay), pos2(bx, by), mods);
        }
        if let Some((dx, dy)) = two(&s["wheel"]) {
            self.frame(vec![Event::MouseWheel {
                unit: egui::MouseWheelUnit::Point,
                delta: vec2(dx, dy),
                phase: egui::TouchPhase::Move,
                source: egui::MouseWheelSource::Wheel,
                modifiers: mods,
            }]);
        }
        if let Some(t) = s["type"].as_str() {
            let all = Modifiers {
                ctrl: true,
                command: true,
                ..Default::default()
            };
            self.key(Key::A, all);
            self.frame(vec![Event::Text(t.into())]);
            if s["enter"].as_bool() == Some(true) {
                self.key(Key::Enter, Modifiers::NONE);
            }
        }
        if let Some(k) = s["key"].as_u64() {
            self.key(KEYS[k as usize], mods);
        }
        if let Some((w, h)) = two(&s["size"]) {
            self.h.set_size(vec2(w, h));
        }
        for _ in 0..s["wait"].as_u64().unwrap_or(0) {
            self.frame(vec![]);
        }
        self.frame(vec![Event::ModifiersChanged(Modifiers::NONE)]);
        self.frame(vec![]);
    }

    fn key(&mut self, key: Key, modifiers: Modifiers) {
        for pressed in [true, false] {
            self.frame(vec![Event::Key {
                key,
                physical_key: None,
                pressed,
                repeat: false,
                modifiers,
            }]);
        }
    }

    fn drag(&mut self, a: Pos2, b: Pos2, mods: Modifiers) {
        self.frame(vec![Event::PointerMoved(a)]);
        self.pointer(a, true, PointerButton::Primary, mods);
        for k in [0.1, 0.5, 1.0] {
            self.frame(vec![Event::PointerMoved(a + (b - a) * k)]);
        }
        self.pointer(b, false, PointerButton::Primary, mods);
    }

    /// The work there is done to its end.
    fn finish(&mut self) {
        for _ in 0..5000 {
            if !self.h.state().s.busy() {
                return;
            }
            self.frame(vec![]);
        }
        let left: Vec<String> = (self.h.state().s.jobs().iter())
            .map(|j| format!("{:?} {:?}", j.kind, j.state))
            .collect();
        panic!("the work never ended: {left:?}");
    }
}

thread_local! {
    /// the controls pressed, how often each
    static PRESSED: RefCell<BTreeMap<String, usize>> = const { RefCell::new(BTreeMap::new()) };
    /// where the last panic was, and what it said
    static SAID: RefCell<String> = const { RefCell::new(String::new()) };
}

fn said() -> String {
    SAID.with(|s| s.borrow().clone())
}

/// The steps run: why they ended the app, if they did.
fn replay(open: &str, steps: &[Value]) -> Option<String> {
    let r = catch_unwind(AssertUnwindSafe(|| {
        let mut run = Run::new(open);
        run.finish();
        for s in steps {
            run.step(s);
        }
        run.finish();
    }));
    r.err().map(|_| said())
}

fn shake(seed: u64, n: usize) -> Option<(&'static str, Vec<Value>, String)> {
    let mut r = Rng(seed.wrapping_mul(0x9876_5432_1fed_cba9));
    let open = OPEN[seed as usize % OPEN.len()];
    let mut steps = vec![];
    let ended = catch_unwind(AssertUnwindSafe(|| {
        let mut run = Run::new(open);
        run.finish();
        for _ in 0..n {
            let s = next(&mut r, &run.h);
            steps.push(s.clone());
            run.step(&s);
        }
        run.finish();
    }));
    ended.err().map(|_| (open, steps, said()))
}

/// The steps without those the failure does not need.
fn cut_down(open: &str, mut steps: Vec<Value>) -> Vec<Value> {
    let mut size = steps.len() / 2;
    while size > 0 {
        let mut at = 0;
        while at < steps.len() {
            let mut fewer = steps.clone();
            fewer.drain(at..(at + size).min(steps.len()));
            if replay(open, &fewer).is_some() {
                steps = fewer;
            } else {
                at += size;
            }
        }
        size /= 2;
    }
    steps
}

#[test]
fn nothing_pressed_on_the_screen_ends_the_app() {
    let dir = std::env::temp_dir().join(format!("wireskein-shake-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let mut c = std::process::Command::new(std::env::current_exe().unwrap());
    c.args(["--exact", "inside", "--ignored", "--nocapture"])
        .env_clear()
        .current_dir(&dir);
    for home in ["HOME", "USERPROFILE", "TMPDIR", "TEMP", "TMP", "PATH", "WSK_SHAKE_IN"] {
        c.env(home, &dir);
    }
    // (Windows starts nothing without the first; the second: which seeds)
    for keep in [
        "SystemRoot",
        "WSK_SHAKE",
        "WSK_SHAKE_STEPS",
        "WSK_SHAKE_PRESSED",
        "RUST_BACKTRACE",
    ] {
        if let Some(v) = std::env::var_os(keep) {
            c.env(keep, v);
        }
    }
    // (asked for by hand: seen as it goes)
    if ["WSK_SHAKE", "WSK_SHAKE_STEPS"]
        .iter()
        .any(|v| std::env::var_os(v).is_some())
    {
        c.stderr(std::process::Stdio::inherit());
    }
    let o = c.output().unwrap();
    let _ = std::fs::remove_dir_all(&dir);
    let (out, err) = (String::from_utf8_lossy(&o.stdout), String::from_utf8_lossy(&o.stderr));
    assert!(o.status.success() && out.contains("1 passed"), "{out}\n{err}");
}

/// Run by the test above, in the process it made for it (see the module's words): not to be run by itself.
#[test]
#[ignore = "run by the test above, in a process of its own"]
fn inside() {
    // (`--ignored` or `--include-ignored` given to all the tests)
    let Some(home) = std::env::var_os("WSK_SHAKE_IN") else {
        return;
    };
    let home = std::fs::canonicalize(home).unwrap();
    for d in [std::env::current_dir().unwrap(), wireskein_gui::app::default_dir()] {
        assert_eq!(std::fs::canonicalize(d).unwrap(), home, "not in a directory of its own");
    }
    std::panic::set_hook(Box::new(|i| {
        let what = (i.payload().downcast_ref::<String>().cloned())
            .or(i.payload().downcast_ref::<&str>().map(|s| s.to_string()))
            .unwrap_or_default();
        let at = i
            .location()
            .map_or(String::new(), |l| format!("{}:{}", l.file(), l.line()));
        SAID.with(|s| *s.borrow_mut() = format!("{at}: {what}"));
    }));
    let (from, to, n) = match std::env::var("WSK_SHAKE") {
        Ok(v) => {
            let (a, b) = v.split_once("..").expect("WSK_SHAKE=FIRST..END");
            (a.parse().unwrap(), b.parse().unwrap(), 80)
        }
        Err(_) => (0, OPEN.len() as u64, 30),
    };
    watch();
    if let Ok(v) = std::env::var("WSK_SHAKE_STEPS") {
        let v: Value = serde_json::from_str(&v).expect("WSK_SHAKE_STEPS");
        let (open, steps) = (v[0].as_str().unwrap(), v[1].as_array().unwrap());
        let why = replay(open, steps);
        let few = why.is_some().then(|| json!(cut_down(open, steps.clone())));
        *DOING.lock().unwrap() = None;
        assert!(why.is_none(), "{why:?}\n{few:?}");
        return;
    }
    let mut told: Vec<String> = vec![];
    for (open, steps) in FOUND {
        let steps: Vec<Value> = serde_json::from_str(steps).unwrap();
        if let Some(why) = replay(open, &steps) {
            told.push(format!("{open:?}, found before: {why}"));
        }
    }
    let mut seen: Vec<String> = vec![];
    for seed in from..to {
        let t = Instant::now();
        let ended = shake(seed, n);
        eprintln!("seed {seed}: {:.1} s", t.elapsed().as_secs_f64());
        let Some((open, steps, why)) = ended else { continue };
        // (each place once)
        let at = why.split(": ").next().unwrap_or("").to_string();
        if seen.contains(&at) {
            continue;
        }
        seen.push(at);
        let few: Vec<String> = cut_down(open, steps).iter().map(|s| s.to_string()).collect();
        let t = format!("seed {seed}, {open:?}: {why}\n  [{}]", few.join(",\n   "));
        eprintln!("FAILED {t}");
        told.push(t);
    }
    *DOING.lock().unwrap() = None;
    let _ = std::panic::take_hook();
    // (`WSK_SHAKE_PRESSED=1`: what was reached)
    PRESSED.with(|p| {
        eprintln!("{} controls pressed", p.borrow().len());
        if std::env::var_os("WSK_SHAKE_PRESSED").is_some() {
            p.borrow().iter().for_each(|(c, n)| eprintln!("{n:5} {c}"));
            (SLOW.lock().unwrap().iter()).for_each(|(t, s)| eprintln!("{:6.2} s {s}", t.as_secs_f64()));
        }
    });
    assert!(told.is_empty(), "{}", told.join("\n"));
}
