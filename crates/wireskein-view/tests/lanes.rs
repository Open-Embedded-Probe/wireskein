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
    assert_eq!(names(i2c)[0], "transactions");
    assert_eq!(names(i2c).last(), Some(&"words"));
    assert_eq!(names(claim(&s, "spi", "MOSI"))[0], "transfers");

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
    let texts: Vec<&str> = (0..3).map(|i| cond.track.text(i)).collect();
    assert_eq!(texts, ["START", "repeated START", "STOP"]);
    assert_eq!(cond.track.short(2), "P");
    // the bit time in words, the frames' lengths, the words by line
    assert_eq!(a.claims[tx].layers[3].track.text(0), "1 bit = 8.6806 µs · 115200 baud");
    let frames = a.claims[i2c].layers.iter().find(|l| l.name == "frames").unwrap();
    assert_eq!(frames.track.text(0), "19 bits");
    let words = a.claims[i2c].layers.iter().find(|l| l.name == "words").unwrap();
    assert!(words.track.text(0).starts_with("SDA 0x"), "{}", words.track.text(0));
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

    let d = s.doc.as_ref().unwrap();
    let scl = d.line_index("SCL").unwrap();
    let tip = s.lane_tip(&LaneKind::Digital(scl)).unwrap();
    assert!(tip.starts_with("SCL\nI2C SCL — confirmed"), "{tip}");
    assert!(tip.contains("changes in this part"), "{tip}");
    let tx = d.line_index("TX").unwrap();
    assert!(
        s.lane_tip(&LaneKind::Digital(tx)).unwrap().contains("115200 baud"),
        "the bus's speed"
    );
    let sclk = d.line_index("SCLK").unwrap();
    assert!(s.lane_tip(&LaneKind::Digital(sclk)).unwrap().contains("50.0000 kHz"));
    let i2c = claim(&s, "i2c", "SDA");
    let layer_tip = s.lane_tip(&LaneKind::Ann { claim: i2c, layer: 0 }).unwrap();
    assert!(layer_tip.contains("transactions: 40 items"), "{layer_tip}");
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

    s.apply(Command::SetLang(Lang::Ja)).unwrap();
    let lanes = s.lanes();
    assert!(lanes.iter().any(|l| l.label == "UART バイト"));
    let tip = s.lane_tip(&LaneKind::Digital(scl)).unwrap();
    assert!(tip.contains("I2C SCL — 確定") && tip.contains("変化"), "{tip}");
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
