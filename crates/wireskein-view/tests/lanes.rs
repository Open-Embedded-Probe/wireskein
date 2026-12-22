//! What the screen says of the lanes of the demo's recording (`demo:buses`, made at once as the web's demo is):
//! each bus's layers in the order a user reads them (what was read first, the reading's framing last), a UART's
//! characters as wide as their frame and I2C's START and STOP at their instant, the channels' names with the roles
//! the analysis gave their lines, and the tips of a channel's name, a layer's name and an item, in both languages.

use wireskein_view::capture::CaptureCmd as K;
use wireskein_view::command::Command;
use wireskein_view::layout::LaneKind;
use wireskein_view::{Lang, Session};

/// The demo captured and analysed.
fn demo() -> Session {
    let mut s = Session::new();
    s.ask_unsaved = false;
    s.set_capture_registry(wireskein_capture::Registry::new().with(Box::new(wireskein_capture::demo_now::DemoNow)));
    s.apply(Command::Capture(K::Demo)).unwrap();
    s.step_capture_tasks();
    // its buses given and the lines named by their roles
    let mut f = s.capture.settings.clone();
    f.buses = wireskein_view::plan::demo_buses();
    let len = K::SetLength(wireskein_view::capture::Length::Seconds(0.1));
    for c in [K::Set(f), K::NameByRoles, len, K::SetRateAuto(true)] {
        s.apply(Command::Capture(c)).unwrap();
    }
    s.apply(Command::Capture(K::Start)).unwrap();
    assert!(s.step_capture_tasks());
    s.apply(Command::Resize { width: 1000.0 }).unwrap();
    while s.step_jobs(1 << 12) {}
    let a = s.analysis().expect("analysed");
    assert!(a.error.is_none(), "{:?}", a.error);
    s
}

fn claim(s: &Session, protocol: &str, line: &str) -> usize {
    s.analysis()
        .unwrap()
        .claims
        .iter()
        .position(|c| c.protocol == protocol && c.roles.iter().any(|(_, l)| l == line))
        .unwrap_or_else(|| panic!("no {protocol} on {line}"))
}

#[test]
fn layers_what_was_read_first_and_items_as_wide_as_they_are() {
    let s = demo();
    let a = s.analysis().unwrap();
    let names = |c: usize| a.claims[c].layers.iter().map(|l| l.name.as_str()).collect::<Vec<_>>();
    let tx = claim(&s, "uart", "TX");
    assert_eq!(names(tx), ["lines", "bytes", "chars", "blocks"]);
    let i2c = claim(&s, "i2c", "SDA");
    // the reading's framing in its order: START / STOP, the words, then the frames
    assert_eq!(names(i2c), ["transactions", "conditions", "words", "frames"]);
    let spi = claim(&s, "spi", "MOSI");
    assert_eq!(names(spi), ["transfers", "words", "words", "frames"]);
    // an SPI bus's words a layer for each line (MOSI first), so they do not lie over each other
    let pins: Vec<Option<&str>> = a.claims[spi].layers.iter().map(|l| l.pin.as_deref()).collect();
    assert_eq!(pins, [None, Some("MOSI"), Some("MISO"), None]);

    // a UART's byte: its frame (10 bits at 2 MS/s and 115200 baud: 174 ticks), not up to the next line's first
    let bytes = &a.claims[tx].layers[1];
    let unit = 2e6 / 115_200.0;
    let mut newlines = 0;
    for (i, it) in bytes.track.items().iter().enumerate() {
        let w = (it.e - it.s) as f64;
        assert!((w - 10.0 * unit).abs() <= 1.5, "byte {i}: {w} ticks");
        if bytes.track.text(i) == "0a" {
            newlines += 1;
        }
    }
    assert_eq!(newlines, 20, "a line's newline each");
    let chars = &a.claims[tx].layers[2];
    assert!(
        chars
            .track
            .items()
            .iter()
            .all(|it| ((it.e - it.s) as f64 - 10.0 * unit).abs() <= 1.5)
    );

    // I2C's START and STOP: at their instant, called by their names
    let cond = a.claims[i2c].layers.iter().find(|l| l.name == "conditions").unwrap();
    assert!(cond.track.items().iter().all(|it| it.e - it.s == 1));
    assert!(cond.track.instant(), "laid out as marks");
    assert!(a.claims[i2c].layers.iter().filter(|l| l.track.instant()).count() == 1);
    let texts: Vec<&str> = (0..3).map(|i| cond.track.text(i)).collect();
    assert_eq!(texts, ["START", "repeated START", "STOP"]);
    assert_eq!(cond.track.short(2), "P");
    // the bit time in words, the frames' lengths, the words by line
    assert_eq!(a.claims[tx].layers[3].track.text(0), "1 bit = 8.6806 µs · 115200 baud");
    let frames = a.claims[i2c].layers.iter().find(|l| l.name == "frames").unwrap();
    assert_eq!(frames.track.text(0), "19 bits");
    // an I2C word: its byte and its acknowledge (the address byte 0xa0, a write to 0x50)
    let words = a.claims[i2c].layers.iter().find(|l| l.name == "words").unwrap();
    assert_eq!(words.pin.as_deref(), Some("SDA"));
    assert_eq!(words.track.text(0), "0xa0 ACK");
    let nack = (0..words.len())
        .find(|&i| words.track.text(i).ends_with("NACK"))
        .unwrap();
    assert!(words.track.short(nack).ends_with('!'));
    assert_eq!(a.claims[spi].layers[1].track.text(0), "0x9f");
    // the buses' clocks: an I2C SCL's from its frames' bits, an SPI clock's from its transfers' periods
    assert_eq!(a.claims[i2c].clock_rate(Some(2e6)), Some(100e3));
    assert!(a.claims[i2c].clock_hz.is_none());
    assert_eq!(a.claims[spi].clock_rate(None).map(|f| f.round()), Some(50e3));
    // an SPI transfer's text: its lines' values, not the clock's own measures
    let tr = &a.claims[claim(&s, "spi", "MOSI")].layers[0];
    assert!(!tr.track.text(0).contains("_ns"), "{}", tr.track.text(0));
}

#[test]
fn channel_names_with_roles_and_tips_in_both_languages() {
    let mut s = demo();
    let lanes = s.lanes();
    let tag = |name: &str| {
        lanes
            .iter()
            .find(|l| matches!(l.kind, LaneKind::Digital(_)) && l.label == name)
            .map(|l| l.tag.clone())
            .unwrap_or_else(|| panic!("no lane {name}"))
    };
    assert_eq!(tag("TX"), "(UART DATA)");
    // the role left out where the name says it
    assert_eq!(tag("SCL"), "(I2C)");
    assert_eq!(tag("SCLK"), "(SPI CLK)");
    assert!(tag("RX").starts_with("(UART DATA"), "{}", tag("RX"));
    // the annotation lanes named in words, the bus's first layer what it read
    let ann: Vec<&str> = lanes
        .iter()
        .filter(|l| matches!(l.kind, LaneKind::Ann { .. }))
        .map(|l| l.label.as_str())
        .collect();
    assert_eq!(&ann[..3], ["UART text lines", "UART bytes", "UART characters"]);
    assert!(
        ann.contains(&"I2C transactions") && ann.contains(&"I2C START/STOP"),
        "{ann:?}"
    );
    // a line's words named by it where the bus has words of another; I2C's only of SDA
    assert!(
        ann.contains(&"SPI words MOSI") && ann.contains(&"SPI words MISO") && ann.contains(&"I2C words"),
        "{ann:?}"
    );

    let d = s.doc.as_ref().unwrap();
    let scl = d.line_index("SCL").unwrap();
    let tip = s.lane_tip(&LaneKind::Digital(scl)).unwrap();
    // the bus's speed: SCL's rate as its frames' bits tell it
    assert!(tip.starts_with("SCL\nI2C SCL · 100 kHz — confirmed"), "{tip}");
    assert!(tip.contains("changes in this part"), "{tip}");
    let tx = d.line_index("TX").unwrap();
    assert!(
        s.lane_tip(&LaneKind::Digital(tx)).unwrap().contains("115200 baud"),
        "the bus's speed"
    );
    let sclk = d.line_index("SCLK").unwrap();
    assert!(
        s.lane_tip(&LaneKind::Digital(sclk))
            .unwrap()
            .contains("SPI CLK · 50 kHz")
    );
    let i2c = claim(&s, "i2c", "SDA");
    let layer_tip = s.lane_tip(&LaneKind::Ann { claim: i2c, layer: 0 }).unwrap();
    assert!(layer_tip.contains("transactions: 40 items"), "{layer_tip}");
    // the roles once where the lines are called by them, the bus's speed
    assert!(
        layer_tip.starts_with("I2C (SCL, SDA) · 100 kHz — confirmed"),
        "{layer_tip}"
    );
    let cond = s.analysis().unwrap().claims[i2c]
        .layers
        .iter()
        .position(|l| l.name == "conditions")
        .unwrap();
    let item = s
        .item_tip(
            &LaneKind::Ann {
                claim: i2c,
                layer: cond,
            },
            2,
        )
        .unwrap();
    assert!(item.starts_with("STOP  (I2C START/STOP)\n"), "{item}");
    // an instant: its time alone, no range
    assert!(!item.contains(" – "), "{item}");
    let tr = s.item_tip(&LaneKind::Ann { claim: i2c, layer: 0 }, 0).unwrap();
    assert!(tr.contains(" – "), "{tr}");

    s.apply(Command::SetLang(Lang::Ja)).unwrap();
    let lanes = s.lanes();
    assert!(lanes.iter().any(|l| l.label == "UART バイト"));
    let tip = s.lane_tip(&LaneKind::Digital(scl)).unwrap();
    assert!(
        tip.contains("I2C SCL · 100 kHz — 確定") && tip.contains("変化"),
        "{tip}"
    );
    assert!(lanes.iter().any(|l| l.label == "SPI ワード MOSI"));
    let layer_tip = s.lane_tip(&LaneKind::Ann { claim: i2c, layer: 0 }).unwrap();
    assert!(layer_tip.contains("トランザクション: 40 件"), "{layer_tip}");
}

#[test]
fn the_time_under_the_pointer_beside_its_line_inside_the_plot() {
    use wireskein_view::scene::{POINTER_TIME_GAP, pointer_time_x};
    // right of the line, or left of it near the right end; never past either end
    assert_eq!(pointer_time_x(100.0, 80.0, 1000.0), 100.0 + POINTER_TIME_GAP);
    let x = pointer_time_x(980.0, 80.0, 1000.0);
    assert_eq!(x, 980.0 - POINTER_TIME_GAP - 80.0);
    assert_eq!(pointer_time_x(10.0, 80.0, 50.0), 0.0);
}

#[test]
fn an_instant_a_mark_its_text_beside_it_in_the_scene() {
    use wireskein_view::ann::{MARK_GAP, MARK_HALF};
    use wireskein_view::scene::{LaneContent, mark_rects};
    let mut s = demo();
    let i2c = claim(&s, "i2c", "SDA");
    let cond = s.analysis().unwrap().claims[i2c]
        .layers
        .iter()
        .position(|l| l.name == "conditions")
        .unwrap();
    // the first transaction close: START, repeated START, STOP marks, each called by its name
    s.apply(Command::ShowRange { t0: 3960.0, t1: 5000.0 }).unwrap();
    let v = s.focus;
    let sc = s.scene(v, 7.0).unwrap();
    let lane = sc
        .lanes
        .iter()
        .find(|l| {
            l.lane.kind
                == LaneKind::Ann {
                    claim: i2c,
                    layer: cond,
                }
        })
        .unwrap();
    let LaneContent::Ann(boxes) = &lane.content else {
        panic!("{:?}", lane.content)
    };
    let marks: Vec<_> = boxes.iter().filter(|b| b.at.is_some()).collect();
    assert_eq!(marks.len(), 3, "{boxes:?}");
    let texts: Vec<&str> = marks.iter().map(|b| b.text.as_deref().unwrap_or("")).collect();
    assert_eq!(texts, ["START", "repeated START", "STOP"]);
    assert!(
        (marks[0].at.unwrap() - sc.viewport.x_of(4000.0)).abs() < 1.0,
        "the START's instant"
    );
    for b in &marks {
        let x = b.at.unwrap();
        assert_eq!(b.x0, x - MARK_HALF);
        let (t0, t1) = b.text_span();
        assert_eq!(t0, x + MARK_HALF + MARK_GAP);
        assert!(t1 - t0 >= b.text.as_ref().unwrap().len() as f32 * 7.0, "{b:?}");
        assert!(b.row.is_some());
    }
    // the pointer finds a mark anywhere on it
    let x = marks[0].at.unwrap();
    let hit = wireskein_view::scene::ann_box_at(boxes, x + MARK_HALF - 0.5).unwrap();
    assert_eq!(hit.row, marks[0].row);
    // the mark: a line down the lane and a head at its top, MARK_HALF each side
    let r = mark_rects(100.0, 10.0, 40.0);
    assert_eq!(r[0], (99.0, 10.0, 101.0, 40.0));
    assert_eq!((r[1].0, r[1].2), (100.0 - MARK_HALF, 100.0 + MARK_HALF));
    assert!(r.iter().all(|q| q.1 >= 10.0 && q.3 <= 40.0 && q.0 < q.2));
}
