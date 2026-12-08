//! A device's settings beyond the shared form (`Caps::options`): declared with their type, range and default,
//! set on a request by name (`Request::set_option`), refused out of range or when not declared; the demo device's
//! analog lines, its arming and its trigger's timeout.

use serde_json::{Value, json};
use wireskein_capture::demo::{Demo, analog_raw, analog_volts};
use wireskein_capture::driver::Field;
use wireskein_capture::source::Registry;
use wireskein_capture::{Chan, Ctl, Open, OptionCap, OptionKind, Request};

fn reg() -> Registry {
    Registry::new().with(Box::new(Demo))
}

fn caps(source: &str) -> wireskein_capture::Caps {
    let addr = source.split_once(':').unwrap().1;
    let mut d = wireskein_capture::Driver::open(&Demo, addr, &Open::new("t")).unwrap();
    d.caps().unwrap()
}

#[test]
fn an_option_checks_its_values() {
    let o = OptionCap::new("n", "N", OptionKind::Int { min: 1, max: 10 }, Value::Null, "", "");
    assert!(o.check(&json!(5)).is_ok() && o.check(&Value::Null).is_ok());
    assert!(o.check(&json!(0)).is_err() && o.check(&json!(1.5)).is_err() && o.check(&json!("5")).is_err());
    let l = OptionCap::new("l", "L", OptionKind::IntList { min: 1, max: 9 }, Value::Null, "", "");
    assert!(l.check(&json!([1, 9])).is_ok() && l.check(&json!([])).is_ok());
    assert!(l.check(&json!([0])).is_err() && l.check(&json!(3)).is_err());
    let c = OptionCap::new("c", "C", OptionKind::Choice(vec!["a".into()]), json!("a"), "", "");
    assert!(c.check(&json!("a")).is_ok() && c.check(&json!("b")).is_err());
    let f = OptionCap::new("f", "F", OptionKind::Float { min: 0.5, max: 2.0 }, json!(1.0), "s", "");
    assert!(f.check(&json!(2)).is_ok() && f.check(&json!(2.5)).is_err());
    assert!(
        OptionCap::new("b", "B", OptionKind::Bool, json!(false), "", "")
            .check(&json!(1))
            .is_err()
    );
    assert_eq!(f.to_json()["kind"], json!({"float": [0.5, 2.0]}));
}

#[test]
fn a_request_s_settings_by_name() {
    let mut r = Request::new(vec![("A".into(), "D0".into())], 1_000_000, 100);
    r.set_option("arm_now", &json!(true)).unwrap();
    r.set_option("timeout_s", &json!(2.5)).unwrap();
    r.set_option("glitch_filter_ns", &json!(50)).unwrap();
    r.set_option("input_hysteresis", &json!(false)).unwrap();
    r.set_option("fast", &json!([115200, 921600])).unwrap();
    r.set_option("analog_rate_hz", &json!(1000)).unwrap();
    r.set_option("mine", &json!("x")).unwrap();
    assert!(r.arm_now && r.timeout_s == 2.5);
    assert_eq!(
        (r.glitch_filter_ns, r.input_hysteresis, r.fast.clone(), r.analog_rate_hz),
        (Some(50), Some(false), Some(vec![115200, 921600]), Some(1000))
    );
    assert_eq!(r.option_value("mine"), Some(json!("x")));
    assert_eq!(r.option_value("fast"), Some(json!([115200, 921600])));
    // the wrong type refused, on its field
    let e = r.set_option("glitch_filter_ns", &json!("long")).unwrap_err();
    assert_eq!(e.field, Field::GlitchFilter);
    // null: back to none
    r.set_option("fast", &Value::Null).unwrap();
    r.set_option("mine", &Value::Null).unwrap();
    r.set_option("timeout_s", &Value::Null).unwrap();
    assert!(r.fast.is_none() && r.options.is_empty() && r.timeout_s == 10.0);
    assert_eq!(r.option_value("timeout_s"), None);
}

#[test]
fn the_demo_declares_its_settings_and_refuses_others() {
    let stream = caps("demo:counter");
    assert!(
        stream.options.is_empty(),
        "a stream device without analog lines has none"
    );
    let mem = caps("demo:?type=memory&analog=2");
    let keys: Vec<&str> = mem.options.iter().map(|o| o.key.as_str()).collect();
    assert_eq!(keys, ["analog_rate_hz", "analog_samples", "arm_now", "timeout_s"]);
    assert_eq!(mem.lines.iter().filter(|l| l.analog).count(), 2);
    assert!(mem.to_json()["options"].as_array().unwrap().len() == 4);
    let mut r = Request::new(vec![("A".into(), "D0".into())], 1_000_000, 100);
    r.set_option("timeout_s", &json!(0.0001)).unwrap();
    let e = mem.check_field(&r).unwrap_err();
    assert_eq!(e.field, Field::Trigger);
    assert!(e.reason.starts_with("timeout_s"), "{}", e.reason);
    r.set_option("timeout_s", &json!(1.0)).unwrap();
    assert!(mem.check_field(&r).is_ok());
    // one of its own it does not have
    r.set_option("colour", &json!("red")).unwrap();
    let e = mem.check_field(&r).unwrap_err();
    assert_eq!(e.field, Field::Other);
    assert!(
        e.reason.contains("colour") && e.reason.contains("arm_now"),
        "{}",
        e.reason
    );
    // a request's own field a device does not declare is left to it, as before
    let mut q = Request::new(vec![("A".into(), "D0".into())], 1_000_000, 100);
    q.input_hysteresis = Some(true);
    assert!(stream.check_field(&q).is_ok());
}

#[test]
fn the_demo_s_analog_lines_and_its_trigger_on_one() {
    // a one-shot of 1000 logic samples at 1 MHz, A1 at 100 kHz: 100 samples of its sine
    let mut r = Request::new(vec![("L".into(), "D0".into())], 1_000_000, 1000);
    r.analog = vec![("V".into(), "A1".into(), None)];
    r.analog_rate_hz = Some(100_000);
    let a = reg()
        .capture("demo:?type=memory&pace=fast&analog=2", &r, &Open::new("t"), &Ctl::new())
        .unwrap();
    let an: Vec<&wireskein_capture::AnalogChan> = a
        .channels
        .iter()
        .filter_map(|c| match c {
            Chan::Analog(x) => Some(x.as_ref()),
            _ => None,
        })
        .collect();
    assert_eq!(an.len(), 1);
    let x = an[0];
    assert_eq!((x.name.as_str(), x.n, x.width), ("V", 100, 16));
    let raw = |j: usize| u16::from_le_bytes([x.data[2 * j], x.data[2 * j + 1]]);
    for j in 0..100 {
        assert_eq!(raw(j), analog_raw(1, j as u64));
    }
    // written as a recording: an analog channel in volts
    let cap = wireskein_capture::to_capture(&a, &Default::default()).unwrap();
    assert_eq!(cap.parts[0].analog.len(), 1);
    // a trigger on it, rising through 1.65 V: where the sine of A0 first crosses it, at the logic rate
    let mut t = Request::new(vec![("L".into(), "D0".into())], 1_000_000, 200);
    t.analog = vec![("V".into(), "A0".into(), None)];
    t.trigger = Some(("V".into(), "rise".into()));
    t.trigger_volts = Some(1.65);
    let a = reg()
        .capture("demo:?type=memory&pace=fast&analog=1", &t, &Open::new("t"), &Ctl::new())
        .unwrap();
    let at = a.meta["trigger_sample"].as_u64().unwrap();
    let start = a.meta["counter_start"].as_u64().unwrap();
    let j = start + at;
    assert!(
        analog_volts(analog_raw(0, j)) >= 1.65 && analog_volts(analog_raw(0, j - 1)) < 1.65,
        "{j}"
    );
    // a voltage the sine never reaches: refused at its end, not waited for forever
    t.trigger_volts = Some(4.0);
    assert!(
        reg()
            .capture("demo:?type=memory&pace=fast&analog=1", &t, &Open::new("t"), &Ctl::new())
            .is_err()
    );
}

#[test]
fn the_demo_arms_at_once_and_times_out() {
    // L4 falls at sample 32 first; with 100 samples before the trigger asked it is looked for from 100 (at 128)
    let mut r = Request::new(vec![("L4".into(), "D4".into())], 1_000_000, 300);
    r.trigger = Some(("L4".into(), "fall".into()));
    r.pretrigger = Some(100);
    let src = "demo:?type=memory&pace=fast";
    let a = reg().capture(src, &r, &Open::new("t"), &Ctl::new()).unwrap();
    assert_eq!(
        (a.meta["trigger_sample"].as_u64(), a.meta["counter_start"].as_u64()),
        (Some(100), Some(28))
    );
    // armed at once: the first fall (32), fewer samples before it
    r.arm_now = true;
    let a = reg().capture(src, &r, &Open::new("t"), &Ctl::new()).unwrap();
    assert_eq!(
        (a.meta["trigger_sample"].as_u64(), a.meta["counter_start"].as_u64()),
        (Some(32), Some(0))
    );
    // a trigger 2^20 samples in at 1 kHz (1048 s) is past a 1 s timeout
    let mut slow = Request::new(vec![("L".into(), "D20".into())], 1_000, 10);
    slow.trigger = Some(("L".into(), "rise".into()));
    slow.timeout_s = 1.0;
    let e = reg()
        .capture(
            "demo:?type=memory&pace=fast&lines=24",
            &slow,
            &Open::new("t"),
            &Ctl::new(),
        )
        .unwrap_err();
    assert!(e.to_string().contains("no trigger within 1 s"), "{e}");
    // "trigger now": the samples from where it is (armed at once, without waiting: the first)
    let ctl = Ctl::new();
    ctl.force_trigger();
    let a = reg()
        .capture("demo:?type=memory&pace=fast&lines=24", &slow, &Open::new("t"), &ctl)
        .unwrap();
    assert_eq!(
        (a.meta["trigger_sample"].as_u64(), a.meta["counter_start"].as_u64()),
        (Some(0), Some(0))
    );
    // at the rate asked it waits, and takes them from where it has got to when asked (from another thread)
    let ctl = Ctl::new();
    let c2 = ctl.clone();
    let asks = std::thread::spawn(move || {
        std::thread::sleep(std::time::Duration::from_millis(150));
        c2.force_trigger();
    });
    let a = reg()
        .capture("demo:?type=memory&lines=24", &slow, &Open::new("t"), &ctl)
        .unwrap();
    asks.join().unwrap();
    let start = a.meta["counter_start"].as_u64().unwrap();
    assert!((100..900).contains(&start), "{start}");
}
