//! A request refused says the field its reason is about (`Caps::check_field`, `Request::check_field`), with the
//! same reason as `check` gives the CLI.

use wireskein_capture::driver::{Field, LineCap, MemoryCaps, RateLimit, StreamCaps, Thresholds};
use wireskein_capture::request::{Mode, Request};
use wireskein_capture::{Caps, Error};

fn caps() -> Caps {
    Caps {
        lines: ["D0", "D1"]
            .iter()
            .map(|id| LineCap {
                id: id.to_string(),
                analog: false,
            })
            .collect(),
        from_first: false,
        rates: vec![],
        stream: Some(StreamCaps {
            limits: vec![RateLimit {
                lines: 2,
                max_hz: 1_000_000,
            }],
            ..Default::default()
        }),
        memory: Some(MemoryCaps {
            limits: vec![RateLimit {
                lines: 2,
                max_hz: 2_000_000,
            }],
            bytes: Some(1000),
            ..Default::default()
        }),
        modes: vec![Mode::OneShot, Mode::Repeat],
        repeats_analog: false,
        external: None,
        triggers: vec!["rise".into()],
        thresholds: Thresholds::Range {
            min: 0.0,
            max: 5.0,
            step: 0.1,
        },
        reductions: vec![],
        firmware: vec![],
        options: vec![],
        extra: Default::default(),
    }
}

fn req() -> Request {
    Request::new(vec![("A".into(), "D0".into())], 1_000_000, 100)
}

/// A change of the request.
type Set = Box<dyn Fn(&mut Request)>;

#[test]
fn each_reason_on_its_field_and_the_same_text_as_check() {
    let c = caps();
    let cases: Vec<(Field, Set)> = vec![
        (Field::Lines, Box::new(|r| r.channels[0].1 = "D9".into())),
        (Field::Lines, Box::new(|r| r.channels.push(("A".into(), "D1".into())))),
        (
            Field::Lines,
            Box::new(|r| r.analog.push(("V".into(), "A0".into(), None))),
        ),
        (
            Field::Mode,
            Box::new(|r| {
                r.mode = Mode::Stream;
                r.duration_s = Some(1.0);
            }),
        ),
        (Field::Rate, Box::new(|r| r.rate_hz = 3_000_000)),
        (Field::Length, Box::new(|r| r.samples = 2000)),
        (
            Field::Pretrigger,
            Box::new(|r| {
                r.trigger = Some(("A".into(), "rise".into()));
                r.pretrigger = Some(5);
            }),
        ),
        (
            Field::Trigger,
            Box::new(|r| r.trigger = Some(("A".into(), "fall".into()))),
        ),
        (
            Field::Trigger,
            Box::new(|r| r.trigger = Some(("B".into(), "rise".into()))),
        ),
        (Field::Threshold, Box::new(|r| r.threshold_v = Some(7.0))),
        (
            Field::Reductions,
            Box::new(|r| r.resolution.push(("A".into(), ("any_high".into(), 8)))),
        ),
        (
            Field::Reductions,
            Box::new(|r| r.resolution.push(("A".into(), ("nope".into(), 8)))),
        ),
        (
            Field::Segments,
            Box::new(|r| {
                r.mode = Mode::Repeat;
                r.segments = None;
            }),
        ),
        (Field::Segments, Box::new(|r| r.segments = Some(2))),
        (Field::GlitchFilter, Box::new(|r| r.glitch_filter_ns = Some(0))),
    ];
    for (k, (field, set)) in cases.iter().enumerate() {
        let mut r = req();
        set(&mut r);
        let refused = c.check_field(&r).unwrap_err();
        assert_eq!(refused.field, *field, "case {k}: {}", refused.reason);
        assert_eq!(c.check(&r), Err(Error::Value(refused.reason.clone())), "case {k}");
        assert_eq!(refused.to_string(), refused.reason);
    }
    assert!(c.check_field(&req()).is_ok());
    // an analog line in a repeat: of the devices that say they take it
    let mut c = c;
    c.lines.push(LineCap {
        id: "A0".into(),
        analog: true,
    });
    let mut r = req();
    r.analog = vec![("V".into(), "A0".into(), None)];
    assert!(c.check_field(&r).is_ok());
    (r.mode, r.segments) = (Mode::Repeat, Some(3));
    assert_eq!(c.check_field(&r).unwrap_err().field, Field::Lines);
    c.repeats_analog = true;
    assert!(c.check_field(&r).is_ok());
    // a stream without its duration: the request's own check, on Length
    let mut r = req();
    r.mode = Mode::Stream;
    assert_eq!(r.check_field().unwrap_err().field, Field::Length);
}
