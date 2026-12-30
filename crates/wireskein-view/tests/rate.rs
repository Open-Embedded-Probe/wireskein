//! How a capture is taken by itself (`wireskein_view::rate`): the rate, the mode and the length from the device, the
//! lines taken and the trigger, never fixed. Made-up devices with real ones' limits; the losses are the demo's.

use wireskein_capture::Caps;
use wireskein_capture::driver::{Held, LineCap, MemoryCaps, RateLimit, StreamCaps};
use wireskein_capture::request::Mode;
use wireskein_view::capture::{CaptureCmd as K, CaptureMode, KnownDevice, Length, LineChoice, Settings, Trigger};
use wireskein_view::command::Command;
use wireskein_view::rate::{Ends, How, Lost, Taking, Why, auto, offered, safe, taking};
use wireskein_view::{Lang, Session};

const M: u64 = 1_000_000;

fn lines(n: usize) -> Vec<LineCap> {
    let line = |k| LineCap {
        id: format!("D{k}"),
        analog: false,
    };
    (0..n).map(line).collect()
}

fn limits(l: &[(usize, u64)]) -> Vec<RateLimit> {
    l.iter().map(|&(lines, max_hz)| RateLimit { lines, max_hz }).collect()
}

/// An FX2 as sigrok's fx2lafw shows it: 8 lines a byte at 24 MS/s, any past D7 two bytes at 12.
fn fx2(n: usize) -> Caps {
    let khz = [
        20, 25, 50, 100, 200, 250, 500, 1000, 2000, 3000, 4000, 6000, 8000, 12000, 16000, 24000,
    ];
    Caps {
        lines: lines(n),
        from_first: true,
        rates: khz.iter().map(|k| k * 1000).collect(),
        stream: Some(StreamCaps {
            limits: limits(&[(8, 24 * M), (16, 12 * M)]),
            ..Default::default()
        }),
        modes: vec![Mode::OneShot, Mode::Stream],
        ..Default::default()
    }
}

/// A probe like an ESP32-P4's on high speed USB: 160 MS/s at most, its stream 1, 2, 4, 8 or 16 bits a sample, one-shots
/// of 65408 bytes kept in its memory.
fn probe() -> Caps {
    let held = [1, 2, 4, 8, 16].map(|n| Held {
        mode: Mode::OneShot,
        trigger: false,
        lines: n,
        max_hz: 160 * M,
        samples: 65408 * 8 / n as u64,
        seconds: None,
    });
    Caps {
        lines: lines(16),
        stream: Some(StreamCaps {
            limits: limits(&[(16, 160 * M)]),
            min_hz: 627_451,
            bytes_per_s: Some(40 * M),
            sample_bits: [1, 2, 4, 8, 16].map(|n| (n, n)).to_vec(),
            ..Default::default()
        }),
        memory: Some(MemoryCaps {
            limits: limits(&[(16, 160 * M)]),
            min_hz: 627_451,
            held: held.to_vec(),
            ..Default::default()
        }),
        modes: vec![Mode::OneShot, Mode::Stream],
        ..Default::default()
    }
}

fn taking_by_hand(on: impl IntoIterator<Item = usize>, mode: CaptureMode) -> Settings {
    let on: Vec<usize> = on.into_iter().collect();
    let line = |k| LineChoice {
        id: format!("D{k}"),
        name: format!("D{k}"),
        on: on.contains(&k),
    };
    Settings {
        lines: (0..16).map(line).collect(),
        mode,
        how: How::Hand,
        ..Default::default()
    }
}

#[test]
fn a_device_that_sends_as_it_takes_goes_at_half_of_what_these_lines_allow() {
    let caps = fx2(16);
    for mode in [CaptureMode::OneShot, CaptureMode::Stream] {
        let rate = |on: Vec<usize>| {
            let a = auto(&taking_by_hand(on, mode), &caps, None).unwrap();
            assert_eq!(a.why, Why::Live);
            (a.ceiling / M, a.rate_hz / M)
        };
        assert_eq!(rate((0..8).collect()), (24, 12));
        assert_eq!(rate(vec![0]), (24, 12), "a byte is sent whatever is taken of it");
        assert_eq!(rate((0..16).collect()), (12, 6));
        assert_eq!(rate(vec![0, 8]), (12, 6), "D8 alone brings the second byte");
    }
    assert!(auto(&taking_by_hand(0..8, CaptureMode::Stream), &Caps::default(), None).is_none());
}

#[test]
fn the_link_s_bytes_limit_a_stream_by_its_lines() {
    let caps = probe();
    let rate = |n: usize| {
        auto(&taking_by_hand(0..n, CaptureMode::Stream), &caps, None)
            .unwrap()
            .rate_hz
            / M
    };
    assert_eq!([16, 8, 4, 2, 1].map(rate), [10, 20, 20, 50, 50]);
    let top = |n: usize| {
        *offered(&taking_by_hand(0..n, CaptureMode::Stream), &caps)
            .last()
            .unwrap()
            / M
    };
    assert_eq!([16, 8, 2].map(top), [20, 40, 160]);
}

#[test]
fn a_device_s_own_memory_holds_the_length_asked() {
    let mut caps = probe();
    let mut s = taking_by_hand(0..8, CaptureMode::OneShot);
    s.length = Length::Seconds(0.01);
    let a = auto(&s, &caps, None).unwrap();
    assert_eq!(a.rate_hz, 5 * M);
    assert!(matches!(a.why, Why::Holds(x) if (x - 0.01).abs() < 1e-9), "{a:?}");
    // how large its memory is not known: half the most
    caps.memory.as_mut().unwrap().held.clear();
    let a = auto(&s, &caps, None).unwrap();
    assert_eq!((a.rate_hz, a.why), (50 * M, Why::Memory));
}

#[test]
fn after_a_loss_the_rate_stays_under_it_on_as_many_lines() {
    let caps = fx2(16);
    let mut known = KnownDevice::default();
    let mut s = taking_by_hand(0..8, CaptureMode::Stream);
    s.rate_hz = 12 * M;
    known.went(&s, &caps, true, 1.0);
    let known: KnownDevice = serde_json::from_str(&serde_json::to_string(&known).unwrap()).unwrap();
    let a = auto(&s, &caps, Some(&known)).unwrap();
    assert_eq!((a.rate_hz, a.why), (8 * M, Why::Lost(12 * M)));
    assert_eq!(safe(&s, &caps, Some(&known)), Some((12 * M - 1, true)));
    // the same bytes a second on 16 lines: under 6
    let wide = taking_by_hand(0..16, CaptureMode::Stream);
    assert_eq!(auto(&wide, &caps, Some(&known)).unwrap().rate_hz, 4 * M);
    // slower without a loss says nothing of it; as fast and as long, it is let go
    let mut k = known.clone();
    s.rate_hz = 8 * M;
    k.went(&s, &caps, false, 1.0);
    assert_eq!(k.lost.len(), 1);
    s.rate_hz = 12 * M;
    k.went(&s, &caps, false, 1.0);
    assert_eq!(k.lost, [] as [Lost; 0]);
}

fn cap(s: &mut Session, c: K) {
    s.apply(Command::Capture(c)).unwrap();
}

fn open(source: &str) -> Session {
    let mut s = Session::new();
    s.ask_unsaved = false;
    s.set_capture_registry(wireskein_capture::Registry::new().with(Box::new(wireskein_capture::demo::Demo)));
    cap(&mut s, K::OpenDevice(source.into()));
    s.step_capture_tasks();
    assert!(s.capture.device.is_some(), "{:?}", s.capture.open_error);
    s
}

#[test]
fn the_form_says_why_and_a_loss_lowers_the_next() {
    let mut s = open("demo:counter?lines=8&max_rate=24M&link=24M&chunk=4096&pace=fast&drop=1");
    let note = |s: &Session| s.capture.rate_note(Lang::En).unwrap();
    assert_eq!(s.capture.settings.rate_hz, 10 * M);
    assert_eq!(
        note(&s).text,
        "half of the most, 24 MS/s: sent to the host as taken, so it needs room"
    );
    assert!(!note(&s).warn && s.capture.rate_note(Lang::Ja).unwrap().text.contains("24 MS/s の半分"));

    // a rate set by hand stands, said when over what is safe
    cap(&mut s, K::SetRate(20 * M));
    assert!(note(&s).warn && note(&s).text.contains("12 MS/s"), "{:?}", note(&s));
    cap(&mut s, K::SetRate(2 * M));
    assert_eq!(s.capture.rate_note(Lang::En), None);

    // a loss: what to take it at, and the next by itself under it
    cap(&mut s, K::SetHow(How::Auto));
    assert_eq!(s.capture.settings.mode, CaptureMode::Stream);
    cap(&mut s, K::Start);
    assert!(s.step_capture_tasks());
    assert!(
        s.capture.run.as_ref().unwrap().try_rate.is_some(),
        "{:?}",
        s.capture.last
    );
    assert_eq!(
        s.capture.loss_advice(Lang::En).unwrap(),
        "Lost at 10 MS/s. Take it again at 5 MS/s or less."
    );
    assert_eq!(s.capture.settings.rate_hz, 5 * M);
    assert!(note(&s).text.contains("under 10 MS/s"), "{:?}", note(&s));
    // by hand at the rate it was lost at: taken as asked, and said
    cap(&mut s, K::SetRate(10 * M));
    assert_eq!(s.capture.settings.rate_hz, 10 * M);
    assert!(note(&s).warn && note(&s).text.contains("lost before at 10 MS/s"));
}

#[test]
fn a_bus_decides_and_says_when_it_is_over_what_is_safe() {
    use wireskein_view::plan::demo_buses;
    let mut s = open("demo:buses?max_rate=3M");
    let mut f = s.capture.settings.clone();
    f.buses = demo_buses();
    cap(&mut s, K::Set(f));
    cap(&mut s, K::SetRateAuto(true));
    assert_eq!(s.capture.settings.rate_hz, 2 * M);
    let n = s.capture.rate_note(Lang::En).unwrap();
    assert!(n.warn && n.text.contains("given; over 1.5 MS/s"), "{n:?}");
    let mut s = open("demo:buses");
    let mut f = s.capture.settings.clone();
    f.buses = demo_buses();
    cap(&mut s, K::Set(f));
    cap(&mut s, K::SetRateAuto(true));
    let n = s.capture.rate_note(Lang::En).unwrap();
    assert!(!n.warn && n.text.starts_with("for the "), "{n:?}");
}

#[test]
fn a_memory_s_length_follows_its_rate() {
    let mut s = open("demo:counter?lines=8&type=memory&memory=64000");
    let st = |s: &Session| (s.capture.settings.rate_hz, s.capture.settings.length);
    assert_eq!(st(&s), (100 * M, Length::Samples(64000)));
    assert_eq!(
        s.capture.how_text(Lang::En),
        "automatic · 100 MS/s · 640 µs (memory full)"
    );
    assert_eq!(
        s.capture.how_text(Lang::Ja),
        "自動 · 100 MS/s · 640 µs（メモリーいっぱい）"
    );
    // by hand: a repeat's parts share it; a length asked goes slower to be held
    cap(&mut s, K::SetMode(CaptureMode::Repeat));
    cap(&mut s, K::SetLength(Length::Seconds(0.0005)));
    cap(&mut s, K::SetSegments(4));
    assert_eq!((st(&s).0, s.capture.settings.how), (20 * M, How::Hand));
    cap(&mut s, K::SetMode(CaptureMode::OneShot));
    cap(&mut s, K::SetLength(Length::Seconds(0.01)));
    assert_eq!(st(&s), (5 * M, Length::Seconds(0.01)));
    let t = Trigger {
        line: "D0".into(),
        kind: "rise".into(),
    };
    cap(&mut s, K::SetTrigger(Some(t)));
    assert_eq!(st(&s), (5 * M, Length::Seconds(0.01)));
    cap(&mut s, K::SetHow(How::Auto));
    assert_eq!(st(&s), (100 * M, Length::Samples(64000)));
}

/// (mode, MS/s, seconds, what ends it) of each way.
fn ways(s: &Settings, caps: &Caps) -> Vec<(CaptureMode, f64, f64, Ends)> {
    [How::Auto, How::Fine, How::Long]
        .into_iter()
        .map(|h| {
            let t: Taking = taking(s, caps, None, h).unwrap();
            (
                t.mode,
                t.rate_hz as f64 / 1e6,
                (t.length.seconds(t.rate_hz) * 1e6).round() / 1e6,
                t.ends,
            )
        })
        .collect()
}

fn triggered(mut s: Settings) -> Settings {
    s.trigger = Some(Trigger {
        line: "D0".into(),
        kind: "rise".into(),
    });
    s
}

#[test]
fn what_each_way_comes_to_on_a_live_device() {
    use CaptureMode::{OneShot, Stream};
    use Ends::{Stopped, Unknown};
    let caps = fx2(16);
    let s = |n| taking_by_hand(0..n, OneShot);
    assert_eq!(
        ways(&s(8), &caps),
        [
            (Stream, 12.0, 0.0, Stopped),
            (Stream, 24.0, 0.0, Stopped),
            (Stream, 1.0, 0.0, Stopped)
        ]
    );
    assert_eq!(
        ways(&s(16), &caps),
        [
            (Stream, 6.0, 0.0, Stopped),
            (Stream, 12.0, 0.0, Stopped),
            (Stream, 0.5, 0.0, Stopped)
        ]
    );
    // a trigger: a one-shot; nothing says how much it keeps
    assert_eq!(
        ways(&triggered(s(8)), &caps),
        [
            (OneShot, 12.0, 1.0, Unknown),
            (OneShot, 24.0, 1.0, Unknown),
            (OneShot, 1.0, 10.0, Unknown)
        ]
    );
    // it cannot be taken until stopped (sigrok-cli on Windows)
    let caps = Caps {
        modes: vec![Mode::OneShot],
        ..caps
    };
    assert_eq!(ways(&s(8), &caps)[0], (OneShot, 12.0, 1.0, Unknown));
}

#[test]
fn what_each_way_comes_to_on_a_device_with_a_memory() {
    use CaptureMode::OneShot;
    use Ends::{Full, Most, Unknown};
    let caps = |bytes: Option<u64>| Caps {
        lines: lines(16),
        memory: Some(MemoryCaps {
            limits: limits(&[(16, 200 * M)]),
            bytes,
            ..Default::default()
        }),
        modes: vec![Mode::OneShot],
        ..Default::default()
    };
    let s = taking_by_hand(0..8, OneShot);
    assert_eq!(
        ways(&s, &caps(Some(1 << 20))),
        [
            (OneShot, 100.0, 0.010486, Full),
            (OneShot, 200.0, 0.005243, Full),
            (OneShot, 10.0, 0.104858, Full)
        ]
    );
    // a large one: bounded in samples, or in time
    assert_eq!(
        ways(&s, &caps(Some(4 << 30))),
        [
            (OneShot, 100.0, 1.342177, Most),
            (OneShot, 200.0, 0.671089, Most),
            (OneShot, 10.0, 10.0, Most)
        ]
    );
    assert_eq!(
        ways(&s, &caps(None)),
        [
            (OneShot, 100.0, 1.0, Unknown),
            (OneShot, 200.0, 0.671089, Unknown),
            (OneShot, 10.0, 10.0, Unknown)
        ]
    );
}

#[test]
fn what_each_way_comes_to_on_a_probe_with_both() {
    use CaptureMode::{OneShot, Stream};
    use Ends::{Full, Stopped};
    let mut caps = probe();
    let s = taking_by_hand(0..8, OneShot);
    // the fastest is its memory's, for a moment
    assert_eq!(
        ways(&s, &caps),
        [
            (Stream, 20.0, 0.0, Stopped),
            (OneShot, 160.0, 0.000409, Full),
            (Stream, 2.0, 0.0, Stopped)
        ]
    );
    // waiting for a trigger it keeps 16 MiB up to 20 MB/s, 64 KiB over it
    for (n, max_hz, samples) in [(8, 20 * M, 16 << 20), (8, 100 * M, 65408)] {
        caps.memory.as_mut().unwrap().held.push(Held {
            mode: Mode::OneShot,
            trigger: true,
            lines: n,
            max_hz,
            samples,
            seconds: None,
        });
    }
    let t = triggered(s);
    assert_eq!(
        auto(
            &Settings {
                how: How::Auto,
                ..t.clone()
            },
            &caps,
            None
        )
        .unwrap()
        .why,
        Why::Larger
    );
    assert_eq!(
        ways(&t, &caps),
        [
            (OneShot, 20.0, 0.838861, Full),
            (OneShot, 100.0, 0.000654, Full),
            (OneShot, 2.0, 8.388608, Full)
        ]
    );
}

#[test]
fn the_choices_say_what_they_come_to_and_one_the_same_is_left_out() {
    let mut s = open("demo:counter?lines=8&max_rate=24M&link=24M&pace=fast");
    let text = |s: &Session| {
        s.capture
            .how_choices(Lang::En)
            .into_iter()
            .map(|c| c.text)
            .collect::<Vec<_>>()
    };
    assert_eq!(
        text(&s),
        [
            "automatic · 10 MS/s · until stopped",
            "fine · 24 MS/s · until stopped",
            "longer · 1 MS/s · until stopped",
            "Set by hand…"
        ]
    );
    let c = &s.capture.how_choices(Lang::Ja)[1];
    assert!(
        c.text.starts_with("細かく見る") && c.detail.contains("データが欠落"),
        "{c:?}"
    );
    // a bus given decides: no slower than it can be read at, nothing longer to offer
    cap(
        &mut s,
        K::AddBus {
            protocol: "i2c".into(),
            speed: Some(100e3),
        },
    );
    assert_eq!(
        text(&s),
        [
            "automatic · 2 MS/s · until stopped",
            "fine · 24 MS/s · until stopped",
            "Set by hand…"
        ]
    );
    // by hand: as they are now. With nothing open they are set on the start screen, in place (nothing is shown
    // over it); with a recording open the capture's settings are shown, where they are set
    let r = s.apply(Command::Capture(K::SetHow(How::Hand))).unwrap();
    assert_eq!(r, wireskein_view::Outcome::None);
    let st = &s.capture.settings;
    assert_eq!(
        (st.mode, st.rate_hz, st.length),
        (CaptureMode::Stream, 2 * M, Length::Seconds(0.0))
    );
}

#[test]
fn a_form_of_before_is_by_hand_unless_it_was_never_set() {
    let old = |rate_auto: bool, length: &str| -> Settings {
        let text =
            format!(r#"{{"source": "demo:buses", "rate_hz": 5000000, "rate_auto": {rate_auto}, "length": {length}}}"#);
        serde_json::from_str(&text).unwrap()
    };
    // a preset: as it was kept
    assert_eq!(old(true, r#"{"Seconds": 0.1}"#).how, How::Hand);
    // the form of the last run: by itself when nothing of it was set
    assert_eq!(old(true, r#"{"Seconds": 0.1}"#).of_last_run().how, How::Auto);
    assert_eq!(old(false, r#"{"Seconds": 0.1}"#).of_last_run().how, How::Hand);
    assert_eq!(old(true, r#"{"Seconds": 2.0}"#).of_last_run().how, How::Hand);
}

/// A device that streams only some of its lines (a CH32H417's fast inputs): those taken at first; with another on, into
/// its memory, trigger or not.
#[test]
fn the_channels_decide_the_way_where_only_some_stream() {
    let mut caps = probe();
    caps.stream.as_mut().unwrap().lines = (8..16).map(|k| format!("D{k}")).collect();
    let way = |on: std::ops::Range<usize>| {
        let s = taking_by_hand(on, CaptureMode::OneShot);
        taking(&s, &caps, None, How::Auto).unwrap().mode
    };
    assert_eq!(way(8..16), CaptureMode::Stream);
    assert_eq!(way(0..8), CaptureMode::OneShot);
    assert_eq!(way(7..9), CaptureMode::OneShot);
}

/// A device whose connection was lost: said as that, a failed capture still, and the rate stays what it was.
#[test]
fn a_lost_connection_says_nothing_of_the_rate() {
    let mut s = open("demo:counter?lines=8&max_rate=2M&unplug=3");
    let rate = s.capture.settings.rate_hz;
    cap(&mut s, K::Start);
    assert!(s.step_capture_tasks());
    let r = s.capture.run.clone().unwrap();
    assert!(
        r.link_lost && r.try_rate.is_none() && !r.losses.is_empty(),
        "{:?}",
        r.losses
    );
    assert_eq!(s.capture.settings.rate_hz, rate);
    assert!(
        s.capture
            .loss_advice(Lang::Ja)
            .unwrap()
            .contains("USB 接続が切れました")
    );
    assert!(!wireskein_view::summary::recording_of(s.doc.as_ref().unwrap()).complete);
}

/// Until stopped: the user's stop, or the disk filling, keeps the recording; neither is a loss.
#[test]
fn a_stream_stopped_or_out_of_room_is_kept_whole() {
    use wireskein_capture::room::{Full, Room};
    let mut s = open("demo:counter?lines=8&max_rate=2M");
    s.capture.room = Some(std::sync::Arc::new(|| {
        let asked = std::sync::atomic::AtomicU64::new(4);
        // (a GiB less each time it is asked)
        Room::with(
            move || Some(asked.fetch_sub(1, std::sync::atomic::Ordering::SeqCst) << 30),
            || None,
        )
    }));
    cap(&mut s, K::Start);
    assert!(s.step_capture_tasks());
    let r = s.capture.run.clone().unwrap();
    assert_eq!((r.ended(), r.losses.len()), (Some(Full::Disk), 0));
    assert!(s.doc.as_ref().unwrap().n_ticks > 0);
    let rows = wireskein_view::summary::recording_of(s.doc.as_ref().unwrap());
    assert!(rows.complete && rows.ended_by.as_deref() == Some("disk"), "{rows:?}");
    assert!(s.capture.ended_note(Lang::Ja).unwrap().contains("ディスク"));

    // of a set length: short of it, which says nothing of the rate
    let before = s.capture.settings.clone();
    cap(&mut s, K::SetHow(How::Hand));
    cap(&mut s, K::SetMode(CaptureMode::Stream));
    cap(&mut s, K::SetLength(Length::Seconds(60.0)));
    cap(&mut s, K::Start);
    assert!(s.step_capture_tasks());
    let r = s.capture.run.clone().unwrap();
    assert_eq!((r.ended(), r.losses.len()), (Some(Full::Disk), 1), "{:?}", r.losses);
    assert!(r.try_rate.is_none() && s.capture.loss_advice(Lang::En).is_none());
    assert!(!wireskein_view::summary::recording_of(s.doc.as_ref().unwrap()).complete);

    // the user's
    cap(&mut s, K::Set(before));
    s.capture.room = None;
    cap(&mut s, K::Start);
    let mut task = s.capture.take_task().unwrap();
    let th = std::thread::spawn(move || {
        task.run();
        task
    });
    let t0 = std::time::Instant::now();
    while s.capture.run.as_ref().unwrap().heard().times == 0 && t0.elapsed().as_secs() < 20 {
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    assert!(s.capture.capturing() && s.capture.progress().unwrap().bytes > 0);
    assert_eq!(s.capture.progress().unwrap().fraction, None);
    cap(&mut s, K::Stop);
    let got = s.capture.finish(th.join().unwrap()).unwrap();
    assert!(got.doc.losses.is_empty() && got.doc.n_ticks > 0);
    assert_eq!(s.capture.run.as_ref().unwrap().ended(), None);
}

/// A device whose lines go together in sets (a CH32's ports): the first lines chosen are of one, the capture of a mix
/// is refused on its lines, and where a stream takes them the stream does - not with a trigger, which it would leave
/// unused.
#[test]
fn lines_of_different_sets_are_not_taken_together() {
    let set = |r: std::ops::Range<usize>| r.map(|k| format!("D{k}")).collect::<Vec<_>>();
    let mut caps = Caps {
        lines: lines(16),
        memory: Some(MemoryCaps {
            limits: limits(&[(8, 100_000)]),
            bytes: Some(8192),
            together: vec![set(0..4), set(4..16)],
            ..Default::default()
        }),
        modes: vec![Mode::OneShot],
        ..Default::default()
    };
    let on = |r: std::ops::Range<usize>| taking_by_hand(r, CaptureMode::OneShot);
    assert_eq!(caps.apart(Mode::OneShot, ["D3", "D4"].into_iter()), Some(("D3", "D4")));
    assert_eq!(caps.apart(Mode::OneShot, ["D4", "D15"].into_iter()), None);
    let mix = Settings {
        source: "demo:buses".into(),
        ..on(2..6)
    };
    let e = wireskein_view::capture::request_of(&mix, Some(&caps), wireskein_view::Lang::En).unwrap_err();
    assert_eq!(e.field, wireskein_view::capture::Field::Lines, "{}", e.text);
    caps.stream = Some(StreamCaps {
        limits: limits(&[(16, 10 * M)]),
        ..Default::default()
    });
    caps.modes.push(Mode::Stream);
    let mode = |s: Settings| {
        let s = Settings { how: How::Auto, ..s };
        [How::Auto, How::Fine, How::Long].map(|how| taking(&s, &caps, None, how).unwrap().mode)
    };
    assert_eq!(mode(on(2..6)), [CaptureMode::Stream; 3]);
    assert_eq!(mode(triggered(on(2..6))), [CaptureMode::OneShot; 3]);
}
