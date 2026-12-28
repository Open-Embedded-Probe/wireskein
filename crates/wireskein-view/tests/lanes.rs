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
    demo_of(0.1)
}

/// The demo captured for `seconds` and analysed.
fn demo_of(seconds: f64) -> Session {
    let mut s = Session::new();
    s.ask_unsaved = false;
    s.set_capture_registry(wireskein_capture::Registry::new().with(Box::new(wireskein_capture::demo_now::DemoNow)));
    s.apply(Command::Capture(K::Demo)).unwrap();
    s.step_capture_tasks();
    // its buses given and the lines named by their roles
    let mut f = s.capture.settings.clone();
    f.buses = wireskein_view::plan::demo_buses();
    let len = K::SetLength(wireskein_view::capture::Length::Seconds(seconds));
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
    // (what the flash on it was told, the demo's 9F, before what it was told in)
    assert_eq!(names(spi), ["SPI NOR flash", "transfers", "words", "words", "frames"]);
    // an SPI bus's words a layer for each line (MOSI first), so they do not lie over each other
    let pins: Vec<Option<&str>> = a.claims[spi].layers.iter().map(|l| l.pin.as_deref()).collect();
    assert_eq!(pins, [None, None, Some("MOSI"), Some("MISO"), None]);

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
    assert_eq!(a.claims[spi].layers[2].track.text(0), "0x9f");
    // the buses' clocks: an I2C SCL's from its frames' bits, an SPI clock's from its transfers' periods
    assert_eq!(a.claims[i2c].clock_rate(Some(2e6)), Some(100e3));
    assert!(a.claims[i2c].clock_hz.is_none());
    assert_eq!(a.claims[spi].clock_rate(None).map(|f| f.round()), Some(50e3));
    // an SPI transfer's text: its lines' values, not the clock's own measures
    let tr = &a.claims[claim(&s, "spi", "MOSI")].layers[1];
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
    let claim_of_i2c = claim(&s, "i2c", "SDA");
    // the annotation lanes named in words, the bus's first layer what it read
    let ann: Vec<&str> = lanes
        .iter()
        .filter(|l| matches!(l.kind, LaneKind::Ann { .. }))
        .map(|l| l.label.as_str())
        .collect();
    // (a UART of text: its text called by the bus, its bytes)
    assert_eq!(&ann[..2], ["UART", "UART bytes"]);
    // an I2C bus is two rows: its one row called by the bus (its transactions, words and START / STOP in it), and
    // its bits; its layers are not a row each
    assert!(ann.contains(&"I2C"), "{ann:?}");
    assert!(
        !ann.iter()
            .any(|a| a.starts_with("I2C ") && *a != "I2C" || *a == "I2C words"),
        "{ann:?}"
    );
    let i2c_rows: Vec<(&LaneKind, &str, bool)> = lanes
        .iter()
        .filter(|l| matches!(l.kind, LaneKind::Ann { claim, .. } if claim == claim_of_i2c))
        .map(|l| (&l.kind, l.label.as_str(), l.head))
        .collect();
    assert_eq!(i2c_rows.len(), 1, "{i2c_rows:?}");
    assert_eq!((i2c_rows[0].1, i2c_rows[0].2), ("I2C", true));
    // an SPI bus: a row for each data line, by its role; the part on it by its name
    let spi: Vec<&&str> = ann.iter().filter(|a| a.starts_with("SPI")).collect();
    assert_eq!(spi, [&"SPI MOSI", &"SPI NOR flash", &"SPI MISO"], "{ann:?}");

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
    assert!(layer_tip.contains("This row follows the zoom"), "{layer_tip}");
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
    assert!(lanes.iter().any(|l| l.label == "SPI MOSI"));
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
    let layer = |name: &str| {
        s.analysis().unwrap().claims[i2c]
            .layers
            .iter()
            .position(|l| l.name == name)
            .unwrap()
    };
    let (cond, tx) = (layer("conditions"), layer("transactions"));
    // the first transaction close: START, repeated START, STOP marks on the bus's one row, between its words, each
    // called by its letter (its name under the pointer)
    s.apply(Command::ShowRange { t0: 3960.0, t1: 5000.0 }).unwrap();
    let v = s.focus;
    let sc = s.scene(v, 7.0).unwrap();
    let lane = sc
        .lanes
        .iter()
        .find(|l| l.lane.kind == LaneKind::Ann { claim: i2c, layer: tx })
        .unwrap();
    let LaneContent::Ann(boxes) = &lane.content else {
        panic!("{:?}", lane.content)
    };
    let marks: Vec<_> = boxes.iter().filter(|b| b.at.is_some()).collect();
    assert_eq!(marks.len(), 3, "{boxes:?}");
    let texts: Vec<&str> = marks.iter().map(|b| b.text.as_deref().unwrap_or("")).collect();
    // (the repeated START stands between two words a bit apart: no room for its letter at this zoom)
    assert_eq!(texts, ["S", "", "P"]);
    assert!(
        (marks[0].at.unwrap() - sc.viewport.x_of(4000.0)).abs() < 1.0,
        "the START's instant"
    );
    for b in marks.iter().filter(|b| b.text.is_some()) {
        let x = b.at.unwrap();
        // its letter beside it: right of the mark, or left of it (the START's: its first word is right after it)
        let (t0, t1) = b.text_span();
        if b.text.as_deref() == Some("S") {
            assert_eq!((t1, b.x1), (x - MARK_HALF - MARK_GAP, x + MARK_HALF), "{b:?}");
        } else {
            assert_eq!((b.x0, t0), (x - MARK_HALF, x + MARK_HALF + MARK_GAP), "{b:?}");
        }
        assert!(t1 - t0 >= b.text.as_ref().unwrap().len() as f32 * 7.0, "{b:?}");
        // (no box of a word under it)
        assert!(
            boxes
                .iter()
                .filter(|o| o.at.is_none())
                .all(|o| o.x1 <= t0 || o.x0 >= t1),
            "{b:?}"
        );
    }
    for b in &marks {
        assert!(b.row.is_some());
        // its item is the START / STOP layer's: the pointer's tip and a press go there
        assert_eq!(b.layer, Some(cond));
        let tip = s.item_tip(&b.lane_of(&lane.lane.kind), b.row.unwrap()).unwrap();
        assert!(tip.contains("(I2C START/STOP)"), "{tip}");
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

/// A channel hidden is a thin lane of its name (no waveform, the layers read on it folded with it) that its eye
/// brings back; the thin lanes left out altogether are said in words, with both ways back.
#[test]
fn a_hidden_channel_is_a_thin_lane_and_is_never_gone_without_a_word() {
    use wireskein_view::chantable::ChanEdit;
    use wireskein_view::layout::{RowKey, THIN_H};
    use wireskein_view::range::NoteKind;
    use wireskein_view::scene::LaneContent;
    let mut s = demo();
    let i2c = claim(&s, "i2c", "SDA");
    let sda = s.doc.as_ref().unwrap().line_index("SDA").unwrap();
    let is_sda = |l: &wireskein_view::layout::Lane| l.kind == LaneKind::Digital(sda);
    let of_i2c = |s: &Session| {
        s.lanes()
            .iter()
            .filter(|l| matches!(l.kind, LaneKind::Ann { claim, .. } | LaneKind::Unread { claim } if claim == i2c))
            .count()
    };
    let before = s.lanes();
    let full = before.iter().find(|l| is_sda(l)).unwrap().height;
    assert!(of_i2c(&s) > 0 && full > THIN_H);
    let edit = |s: &mut Session, shown: bool| {
        s.apply(Command::EditChannels {
            keys: vec!["SDA".into()],
            edit: ChanEdit::Shown(shown),
        })
        .unwrap()
    };
    edit(&mut s, false);
    // the lane is still there, in its place, a line of text high at any scale; its bus's layers folded with it
    let lanes = s.lanes();
    let at = lanes.iter().position(is_sda).unwrap();
    assert_eq!(at, before.iter().position(is_sda).unwrap());
    assert!(lanes[at].thin && lanes[at].height == THIN_H && lanes[at].label == "SDA");
    assert_eq!(of_i2c(&s), 0);
    s.apply(Command::SetLaneScale { scale: Some(3.0) }).unwrap();
    assert_eq!(s.lanes()[at].height, THIN_H);
    assert!(s.lanes().iter().filter(|l| !l.thin).all(|l| l.height != THIN_H));
    s.apply(Command::SetLaneScale { scale: None }).unwrap();
    // nothing of its data is drawn, and the pointer over it is over no line
    let view = s.focus;
    let scene = s.scene(view, 7.0).unwrap();
    let drawn = scene.lanes.iter().find(|l| is_sda(&l.lane)).unwrap();
    assert_eq!(drawn.content, LaneContent::Thin);
    let (lane, line) = s.lane_at(drawn.y + 2.0).unwrap();
    assert!(lane.thin && line.is_none());
    // the table's "shown", the label's eye and the file's `hidden` are the one thing
    let table = s.chan_table();
    assert!(!table.rows.iter().find(|r| r.key == "SDA").unwrap().shown);
    let mark = s.lane_marks(&table).into_iter().find(|m| m.key == "SDA").unwrap();
    assert!(mark.hidden && mark.hide == "Show SDA");
    assert!(s.layout.style("SDA").unwrap().hidden);
    // a row dragged onto the thin lane's upper half goes before it, as on any lane
    assert_eq!(
        s.rows_dropped(&RowKey::Channel("TX".into()), drawn.y + 2.0),
        Some(Command::MoveRowsBefore {
            rows: vec![RowKey::Channel("TX".into())],
            before: Some(RowKey::Channel("SDA".into()))
        })
    );
    assert!(s.line_notes().iter().all(|n| n.kind != NoteKind::Rows));
    // the eye again: as it was
    edit(&mut s, true);
    assert_eq!(s.lanes(), before);

    // very many channels: the thin lanes left out, said in words with both ways back
    edit(&mut s, false);
    let lanes_item = |s: &Session| {
        let band = s.band(wireskein_view::ribbon::RibbonTab::View);
        let g = band.groups.iter().find(|g| g.id == "lanes").unwrap();
        g.items
            .iter()
            .find(|i| i.kind == wireskein_view::ribbon::ItemKind::Command("view.hidden_out"))
            .unwrap()
            .label
            .clone()
    };
    assert_eq!(lanes_item(&s), "Leave hidden lanes out");
    let c = s.command_for("view.hidden_out").unwrap();
    assert_eq!(c, Command::OmitHidden(true));
    s.apply(c).unwrap();
    assert_eq!(lanes_item(&s), "Show hidden lanes thin");
    assert!(!s.lanes().iter().any(is_sda) && of_i2c(&s) == 0);
    let notes = s.line_notes();
    let rows = notes.iter().find(|n| n.kind == NoteKind::Rows).unwrap();
    assert_eq!(
        (rows.text.as_str(), rows.action.as_str()),
        ("Hidden lanes left out: 1", "Show them all")
    );
    let thin = notes.iter().find(|n| n.kind == NoteKind::RowsThin).unwrap();
    assert_eq!(
        (thin.action.as_str(), thin.command),
        ("Show them thin", "view.hidden_out")
    );
    // "show them thin": the switch back, the channel still hidden
    s.apply(s.command_for(thin.command).unwrap()).unwrap();
    assert!(s.lanes().iter().any(|l| is_sda(l) && l.thin));
    assert!(s.line_notes().iter().all(|n| n.kind != NoteKind::Rows));
    // "show them all": every hidden channel shown, the switch as it is (nothing to say while none is hidden)
    s.apply(Command::OmitHidden(true)).unwrap();
    s.apply(s.command_for(rows.command).unwrap()).unwrap();
    assert!(s.layout.omit_hidden && s.layout.hidden_keys().is_empty());
    assert!(s.line_notes().iter().all(|n| n.kind != NoteKind::Rows));
    s.apply(Command::OmitHidden(false)).unwrap();
    assert_eq!(s.lanes(), before);
    // the switch is kept with the layout only when set
    let j = serde_json::to_value(&s.layout).unwrap();
    assert!(j.get("omit_hidden").is_none());
}

/// "Auto" fits the lanes to the view whatever its height: none out of sight, and nothing to scroll by, not a pixel;
/// two views of different heights share one scale, the lower one's, and do not undo each other's.
#[test]
fn fitted_lanes_do_not_scroll() {
    let mut s = demo();
    let view = s.focus;
    let own: f32 = s.lanes().iter().map(|l| l.height).sum();
    let high = |s: &Session| s.lanes().iter().map(|l| l.height).sum::<f32>();
    let mut scales = vec![];
    for room in (own.ceil() as i32..(own * 2.8) as i32).step_by(3).map(|r| r as f32) {
        s.fit_lanes(view, room);
        assert!(!s.fit_lanes(view, room), "fitted once is fitted");
        scales.push(s.layout.scale());
        assert!(high(&s) <= room, "{} lanes high in {room}", high(&s));
        s.apply(Command::ScrollLanes { view, dy: 1e6, room }).unwrap();
        assert_eq!(
            s.lanes_scroll(view, room),
            0.0,
            "room {room}, scale {}",
            s.layout.scale()
        );
        assert_eq!(s.lanes_more(view, room).thumb, None);
    }
    assert!(
        scales[0] == 1.0 && *scales.last().unwrap() > 2.0 && scales.is_sorted(),
        "{scales:?}"
    );

    s.apply(Command::AddView).unwrap();
    let other = s.focus;
    let (tall, low) = (own * 2.0, own * 1.5);
    for _ in 0..4 {
        s.fit_lanes(view, tall);
        s.fit_lanes(other, low);
    }
    let both = s.layout.scale();
    assert!(!s.fit_lanes(view, tall) && !s.fit_lanes(other, low) && high(&s) <= low);
    // the lower one behind another tab, not drawn any more: the other has its height again
    for _ in 0..6 {
        s.fit_lanes(view, tall);
    }
    assert!(s.layout.scale() > both && high(&s) <= tall);
}

/// − and + stop at round scales, 1 among them, from whatever scale "Auto" came to.
#[test]
fn steps_of_the_lanes_height_are_round() {
    let mut s = demo();
    s.layout.fit_scale = 1.85;
    let mut walk = |id: &str| {
        let mut out = vec![];
        loop {
            s.apply(s.command_for(id).unwrap()).unwrap();
            let k = s.layout.scale();
            if out.last() == Some(&k) {
                return out;
            }
            out.push(k);
        }
    };
    assert_eq!(
        walk("view.lanes_shorter"),
        [1.75, 1.5, 1.25, 1.0, 0.9, 0.8, 0.7, 0.6, 0.5]
    );
    assert_eq!(
        walk("view.lanes_taller"),
        [
            0.6, 0.7, 0.8, 0.9, 1.0, 1.25, 1.5, 1.75, 2.0, 2.5, 3.0, 3.5, 4.0, 4.5, 5.0
        ]
    );
}

/// More lanes than the view holds: how many are above and below is counted, a press scrolls a view's height, and
/// where the view is among them is a scroll bar's thumb.
#[test]
fn lanes_out_of_sight_are_counted_above_and_below() {
    let mut s = demo();
    let view = s.focus;
    let total: f32 = s.lanes().iter().map(|l| l.height).sum();
    // all in sight: nothing to say, no bar
    let m = s.lanes_more(view, total + 100.0);
    assert_eq!((m.above, m.below, m.thumb), (0, 0, None));
    assert!(m.above_text.is_empty() && m.below_text.is_empty());
    // a view 120 pixels high
    let room = 120.0;
    let m = s.lanes_more(view, room);
    assert!(m.above == 0 && m.below > 0, "{m:?}");
    assert_eq!(m.below_text, format!("▼ {} more", m.below));
    assert_eq!(m.below_said, format!("{} more lanes below: show them", m.below));
    let (a, b) = m.thumb.unwrap();
    assert!(a == 0.0 && b > 0.0 && b < 1.0, "{m:?}");
    assert!(m.page > 0.0 && m.page < room);
    let counted = s
        .lanes()
        .iter()
        .filter(|l| !matches!(l.kind, LaneKind::Unread { .. }))
        .count();
    // a press at the foot: a page down, some above now, fewer below
    s.apply(Command::ScrollLanes { view, dy: m.page, room }).unwrap();
    let m2 = s.lanes_more(view, room);
    assert!(m2.above > 0 && m2.below < m.below, "{m2:?}");
    assert!(m2.above + m2.below < counted);
    assert_eq!(m2.above_text, format!("▲ {} more", m2.above));
    assert!(m2.thumb.unwrap().0 > 0.0);
    // to the end: none below, the thumb at the foot
    s.apply(Command::ScrollLanes { view, dy: 1e6, room }).unwrap();
    let m3 = s.lanes_more(view, room);
    assert!(m3.below == 0 && m3.above > 0 && m3.below_text.is_empty(), "{m3:?}");
    assert!((m3.thumb.unwrap().1 - 1.0).abs() < 1e-3);
    // in Japanese
    s.lang = Lang::Ja;
    assert_eq!(s.lanes_more(view, room).above_text, format!("▲ ほか {} 行", m3.above));
}

/// A recording with candidates beside the buses read for sure (one scene of the demo: a single SPI transfer and D7's
/// seven characters are too little to be confirmed): a switch between the two sides, each with its count; the row is
/// the side of the bus chosen.
#[test]
fn a_results_list_keeps_the_candidates_on_a_side_of_their_own() {
    let mut s = demo_of(0.005);
    let list = s.lists[0].id;
    let mut p = s.list_pick(list).expect("buses read");
    let labels: Vec<(&str, bool)> = p.sides.iter().map(|x| (x.label.as_str(), x.sure)).collect();
    let claims = &s.analysis().unwrap().claims;
    let read: Vec<_> = claims
        .iter()
        .map(|c| (&c.protocol, &c.roles, &c.verdict, c.score))
        .collect();
    assert_eq!(labels, [("Confirmed 2", true), ("Candidates 2", false)], "{read:?}");
    // (the list opens on the analysis's first bus, whichever side it is of: the buses read for sure pressed)
    if !p.sure {
        s.apply(p.sides[0].cmd.clone()).unwrap();
        p = s.list_pick(list).unwrap();
    }
    assert!(p.sure && p.sides[0].on && !p.sides[1].on);
    assert_eq!(p.row().len(), 2);
    assert!(p.row().iter().all(|i| p.buses[*i].sure));
    // the other side pressed: its first bus is shown, and the row is the candidates
    s.apply(p.sides[1].cmd.clone()).unwrap();
    let q = s.list_pick(list).unwrap();
    assert!(!q.sure && q.sides[1].on && !q.sides[0].on);
    assert_eq!(q.row().len(), 2);
    assert!(q.buses[q.row()[0]].on && !q.buses[q.row()[0]].sure);
    // the candidate's chip says why it is one
    let line = s.result_line();
    let cand = line
        .buses
        .iter()
        .find(|b| b.claim == q.buses[q.row()[0]].claim)
        .unwrap();
    assert!(cand.tip.contains("0.85"), "{}", cand.tip);
}

/// A results list is told what to show in steps: the buses as the line of results' chips, the layers of the one
/// chosen, and what is chosen in words; a press is `ListShow`, and a chip of the line of results chooses the same
/// bus.
#[test]
fn a_results_list_is_chosen_by_its_bus_then_its_layer() {
    let mut s = demo();
    let list = s.lists[0].id;
    let p = s.list_pick(list).expect("buses read");
    // every bus with a layer, in the analysis's order, each as the line of results writes it
    let line = s.result_line();
    let chips: Vec<String> = line.buses.iter().map(|b| b.chip()).collect();
    assert_eq!(p.buses.iter().map(|b| b.chip.clone()).collect::<Vec<_>>(), chips);
    assert!(p.buses.len() >= 3, "{:?}", chips);
    // one is chosen (the list's), and so is one of its layers; both in words
    let on: Vec<&wireskein_view::listpick::PickBus> = p.buses.iter().filter(|b| b.on).collect();
    assert_eq!(on.len(), 1);
    assert_eq!(on[0].claim, s.list(list).unwrap().claim);
    assert_eq!(p.layers.iter().filter(|l| l.on).count(), 1);
    let layer = p.layers.iter().find(|l| l.on).unwrap();
    assert_eq!(p.said, format!("{} — {}", on[0].chip, layer.name));
    assert!((2..=5).contains(&p.layers.len()), "{:?}", p.layers);
    // the demo's buses are all read for sure: no switch, the row is all of them
    assert!(p.sides.is_empty() && p.sure, "{:?}", p.sides);
    assert_eq!(p.row().len(), 4);
    // an SPI bus's two layers of words are told apart by their lines
    let spi = claim(&s, "spi", "MOSI");
    let uart = claim(&s, "uart", "TX");
    let pick = |s: &Session| s.list_pick(list).unwrap();
    let bus = |p: &wireskein_view::listpick::ListPick, c: usize| p.buses.iter().find(|b| b.claim == c).unwrap().clone();
    s.apply(bus(&p, spi).cmd).unwrap();
    let p = pick(&s);
    assert!(bus(&p, spi).on && !bus(&p, uart).on);
    let names: Vec<&str> = p.layers.iter().map(|l| l.name.as_str()).collect();
    assert_eq!(
        names,
        ["SPI NOR flash", "transfers", "words MOSI", "words MISO", "frames"]
    );
    assert!(p.layers[0].on);
    // a layer pressed: the list shows it, with its rows' count on the button
    s.apply(p.layers[2].cmd.clone()).unwrap();
    let p = pick(&s);
    assert!(p.layers[2].on && !p.layers[0].on);
    assert_eq!((s.list(list).unwrap().claim, s.list(list).unwrap().layer), (spi, 2));
    assert_eq!(p.layers[2].count, s.list_len(list));
    assert!(p.said.ends_with("— words MOSI"), "{}", p.said);
    // "next layer" and "previous layer" go around
    s.apply(s.command_for("list.layer_next").unwrap()).unwrap();
    assert_eq!(s.list(list).unwrap().layer, 3);
    for _ in 0..2 {
        s.apply(s.command_for("list.layer_next").unwrap()).unwrap();
    }
    assert_eq!(s.list(list).unwrap().layer, 0);
    s.apply(s.command_for("list.layer_prev").unwrap()).unwrap();
    assert_eq!(s.list(list).unwrap().layer, 4);
    // another bus pressed while "frames" is shown: its layer of that name when it has one, else its first
    let i2c = claim(&s, "i2c", "SDA");
    let p = pick(&s);
    assert_eq!(
        bus(&p, i2c).cmd,
        Command::ListShow {
            list,
            claim: i2c,
            layer: 3
        }
    );
    s.apply(bus(&p, uart).cmd).unwrap();
    assert_eq!((s.list(list).unwrap().claim, s.list(list).unwrap().layer), (uart, 0));
    // a chip of the line of results chooses the same bus here
    s.apply(Command::ShowSummaryTarget(wireskein_view::summary::Target::Bus {
        claim: i2c,
    }))
    .unwrap();
    let p = pick(&s);
    assert!(bus(&p, i2c).on && p.layers[0].on);
    // every bus is found by words of its chip or its lines, whatever the case
    let found = |w: &str| p.matching(w).iter().map(|i| p.buses[*i].claim).collect::<Vec<_>>();
    assert_eq!(found("spi"), [spi]);
    assert_eq!(found("  "), p.buses.iter().map(|b| b.claim).collect::<Vec<_>>());
    assert!(found("uart tx").contains(&uart) && !found("uart tx").contains(&spi));
    assert!(found("no such bus").is_empty());
    assert_eq!(p.more_text(3), "3 more");
    // in Japanese
    s.lang = Lang::Ja;
    let p = pick(&s);
    assert_eq!(p.more_text(3), "ほか 3 件");
    assert!(p.layers.iter().any(|l| l.name == "トランザクション"), "{:?}", p.layers);
}

/// Where a clocked reading took its bits is marked on its clock's lane (`reads`): the analysis's own instants, each
/// on an edge of the clock of the side read on; only where each mark has room, all of those in view or none; not
/// for a reading that gives no instants (a UART); turned off by a command.
#[test]
fn where_the_bits_were_read_is_marked_on_the_clock_s_lane() {
    use wireskein_view::measure::level_before;
    use wireskein_view::reads::MIN_GAP_PX;
    let mut s = demo();
    let view = s.focus;
    let (i2c, spi, uart) = (
        claim(&s, "i2c", "SDA"),
        claim(&s, "spi", "MOSI"),
        claim(&s, "uart", "TX"),
    );
    // the whole recording in view: the clocks' edges are far closer than a mark is wide, so none is drawn
    let all = s.scene(view, 7.0).unwrap();
    assert!(
        all.reads.is_empty(),
        "{:?}",
        all.reads.iter().map(|r| r.marks.len()).collect::<Vec<_>>()
    );
    let (clock, t, rise) = {
        let a = s.analysis().unwrap();
        // a UART's reading gives no clock's instants: no arrows for it, whatever the zoom
        assert!(a.claims[uart].reads.is_none());
        let r = a.claims[i2c].reads.as_ref().expect("I2C's bits");
        // I2C reads on SCL's rising edge
        assert!(r.rise && r.clock == "SCL" && r.data == ["SDA"]);
        assert_eq!(r.values[0].len(), r.t.len());
        let sp = a.claims[spi].reads.as_ref().expect("SPI's bits");
        // (the side the reading used, as its document says it: the same as its params')
        assert_eq!(
            a.claims[spi].params["sample_edge"],
            if sp.rise { "rise" } else { "fall" }
        );
        assert_eq!(sp.data.len(), 2);
        (r.clock.clone(), r.t.clone(), r.rise)
    };
    // every instant is on a rising edge of the line recorded (low before it, high after)
    {
        let d = s.doc.as_ref().unwrap();
        let l = &d.lines[d.line_index(&clock).unwrap()];
        for &k in t.iter().take(200) {
            assert_eq!((level_before(l, k - 1), level_before(l, k + 2)), (0, 1), "at {k}");
        }
    }
    // zoomed on the first nine clocks (a byte and its acknowledge): each mark has room
    let pitch = (t[8] - t[0]) as f64 / 8.0;
    let vp = wireskein_view::Viewport::new(t[0] as f64 - 2.0 * pitch, 12.0 * pitch / 1000.0, 1000.0);
    assert!(pitch / vp.tpp >= MIN_GAP_PX as f64);
    s.apply(Command::SetViewport(vp)).unwrap();
    let sc = s.scene(view, 7.0).unwrap();
    let scl = s.doc.as_ref().unwrap().line_index(&clock).unwrap();
    let m = sc.reads.iter().find(|m| m.claim == i2c).expect("I2C's marks");
    assert_eq!(sc.lanes[m.lane].lane.kind, LaneKind::Digital(scl));
    assert!(m.rise == rise && m.marks.len() >= 9, "{}", m.marks.len());
    // each at its instant, in order, none closer than a mark is wide
    let vp = sc.viewport;
    assert!((m.marks[0].x - vp.x_of(t[0] as f64)).abs() < 0.01);
    assert!(m.marks.windows(2).all(|w| w[1].x - w[0].x >= MIN_GAP_PX));
    // what was read there, in words (the start of an address: SDA's level at that clock)
    let bit = s.analysis().unwrap().claims[i2c].reads.as_ref().unwrap().values[0][0];
    assert_eq!(m.marks[0].said, format!("Read here: SDA {bit}"));
    let near = wireskein_view::reads::mark_at(&sc.reads, m.lane, m.marks[1].x + 2.0, 3.5).unwrap();
    assert_eq!(near, &m.marks[1]);
    assert!(wireskein_view::reads::mark_at(&sc.reads, m.lane, m.marks[1].x + 5.0, 3.5).is_none());
    // zoomed out until two are closer than a mark is wide: none (never some of them)
    let wide = wireskein_view::Viewport::new(vp.t0, pitch / (MIN_GAP_PX as f64 - 1.0), 1000.0);
    s.apply(Command::SetViewport(wide)).unwrap();
    assert!(s.scene(view, 7.0).unwrap().reads.iter().all(|m| m.claim != i2c));
    s.apply(Command::SetViewport(vp)).unwrap();
    // the clock's lane hidden (thin): no marks on it
    s.apply(Command::HideChannel {
        key: clock.clone(),
        hidden: true,
    })
    .unwrap();
    assert!(s.scene(view, 7.0).unwrap().reads.iter().all(|m| m.claim != i2c));
    s.apply(Command::HideChannel {
        key: clock.clone(),
        hidden: false,
    })
    .unwrap();
    // turned off and on again: the View tab's switch, its words saying what a press does
    let label = |s: &Session| {
        let band = s.band(wireskein_view::ribbon::RibbonTab::View);
        let g = band.more.iter().find(|g| g.id == "wave").expect("the group");
        g.items[0].label.clone()
    };
    assert_eq!(label(&s), "Hide the bits on the waveform");
    s.apply(s.command_for("view.read_marks").unwrap()).unwrap();
    assert!(s.layout.read_marks_off && s.scene(view, 7.0).unwrap().reads.is_empty());
    assert_eq!(label(&s), "Show the bits on the waveform");
    s.apply(s.command_for("view.read_marks").unwrap()).unwrap();
    assert!(!s.layout.read_marks_off && !s.scene(view, 7.0).unwrap().reads.is_empty());
    s.lang = Lang::Ja;
    let sc = s.scene(view, 7.0).unwrap();
    let m = sc.reads.iter().find(|m| m.claim == i2c).unwrap();
    assert_eq!(m.marks[0].said, format!("ここで読んだ: SDA {bit}"));
}

/// What was read of a line stands right under that line: an SPI bus's MOSI and MISO each under its own, not both under
/// the first. A line hidden has its row folded with it; one in a folded group leaves its row at the end.
#[test]
fn what_was_read_of_a_line_is_right_under_it() {
    let mut s = demo();
    let above = |s: &Session, row: &str| {
        let ls = s.lanes();
        let at = ls.iter().position(|l| l.label == row)?;
        ls[..at]
            .iter()
            .rev()
            .find(|l| matches!(l.kind, LaneKind::Digital(_)))
            .map(|l| l.label.clone())
    };
    assert_eq!(above(&s, "SPI MOSI").as_deref(), Some("MOSI"));
    assert_eq!(above(&s, "SPI MISO").as_deref(), Some("MISO"));
    assert_eq!(above(&s, "I2C").as_deref(), Some("SDA"));
    assert_eq!(above(&s, "UART bytes").as_deref(), above(&s, "UART").as_deref());
    // each stands by itself: marked as a bus's first row under its line (the flash's, which stands above the MISO's)
    let of_spi = |l: &&wireskein_view::layout::Lane| l.label.starts_with("SPI ");
    assert!(
        s.lanes()
            .iter()
            .filter(of_spi)
            .all(|l| l.head != l.label.ends_with("MISO"))
    );
    // MISO hidden: its row with it, the MOSI's stays
    let (key, hidden) = ("MISO".to_string(), true);
    s.apply(Command::HideChannel { key, hidden }).unwrap();
    assert_eq!(
        (above(&s, "SPI MISO"), above(&s, "SPI MOSI")),
        (None, Some("MOSI".to_string()))
    );
}

/// What every bus was read as is on its data lines, a digit a bit where each has room: a UART's data bits after each
/// start bit, both lines of an SPI bus; not where they have none, nor of a bus not shown.
#[test]
fn each_bit_read_is_written_on_its_data_line_whatever_the_bus() {
    let mut s = demo();
    let view = s.focus;
    let show = |s: &mut Session, a: i64, b: i64| {
        s.apply(Command::ShowRange {
            t0: a as f64,
            t1: b as f64,
        })
        .unwrap();
        s.scene(view, 7.0).unwrap()
    };
    // a UART's character: its eight bits, the first sent the least significant, each in the middle of a tenth
    let uart = claim(&s, "uart", "TX");
    let (c, value) = {
        let l = &s.analysis().unwrap().claims[uart].layers;
        let l = l.iter().find(|l| l.name == "chars").expect("its characters");
        (*l.track.item(0), l.value(0)["value"].as_u64().unwrap())
    };
    let sc = show(&mut s, c.s, c.e - 1);
    let m = sc.bits.iter().find(|m| m.claim == uart).expect("the UART's bits");
    assert_eq!(sc.lanes[m.lane].lane.label, "TX");
    // (its start and stop beside them, dimmer)
    let letters: String = m.bits.iter().map(|b| b.letter).collect();
    assert!(
        letters.starts_with('S') && letters.ends_with('P') && letters.len() == 10,
        "{letters}"
    );
    let data = &m.bits[1..9];
    assert!(m.bits[0].aside && m.bits[9].aside && data.iter().all(|b| !b.aside));
    let read = (data.iter().enumerate()).fold(0, |v, (k, b)| v | (b.bit as u64) << k);
    assert_eq!(read, value);
    let tenth = (sc.viewport.x_of(c.e as f64) - sc.viewport.x_of(c.s as f64)) / 10.0;
    for (k, b) in m.bits.iter().enumerate() {
        let want = sc.viewport.x_of(c.s as f64) + tenth * (k as f32 + 0.5);
        assert!((b.x - want).abs() < tenth * 0.1, "bit {k}: {} {want}", b.x);
    }
    // where each begins, from its start bit's beginning to its stop bit's: half a bit before each middle
    assert_eq!((m.cells.len(), m.over), (10, None));
    for (k, x) in m.cells.iter().enumerate() {
        let want = sc.viewport.x_of(c.s as f64) + tenth * k as f32;
        assert!((x - want).abs() < tenth * 0.1, "bit {k} begins: {x} {want}");
    }
    assert_eq!(wireskein_view::reads::cells_on(&sc.bits, m.lane).count(), 10);
    let b3 = &data[3];
    assert_eq!(b3.said, format!("Read here: TX {} · bit 3", b3.bit));
    assert_eq!(
        wireskein_view::reads::said_at(&sc, m.lane, b3.x + 2.0),
        Some(b3.said.as_str())
    );
    // the whole recording: no bit has room
    let all = show(&mut s, 0, 1 << 30);
    assert!(all.bits.is_empty(), "{:?}", all.bits);
    // an SPI bus's first transfer: each line's bits, as its words say
    let spi = claim(&s, "spi", "MOSI");
    let (t, words) = {
        let l = &s.analysis().unwrap().claims[spi].layers;
        let t = *l.iter().find(|l| l.name == "transfers").unwrap().track.item(0);
        let of = |pin: &str| {
            let l = l
                .iter()
                .find(|l| l.name == "words" && l.pin.as_deref() == Some(pin))
                .unwrap();
            u8::from_str_radix(l.track.short(0), 16).unwrap()
        };
        (t, [("MOSI", of("MOSI")), ("MISO", of("MISO"))])
    };
    let sc = show(&mut s, t.s - 10, t.s + (t.e - t.s) / 2);
    for (pin, word) in words {
        let m = (sc.bits.iter())
            .find(|m| m.claim == spi && sc.lanes[m.lane].lane.label == pin)
            .unwrap_or_else(|| panic!("no bits on {pin}"));
        let first = m.bits[..8].iter().fold(0, |v, b| v << 1 | b.bit);
        assert_eq!(first, word, "{pin}");
    }
    // the bus not shown on the waveform: nor its bits
    s.layout.hidden_claims = vec![spi];
    let sc = s.scene(view, 7.0).unwrap();
    assert!(sc.bits.iter().all(|m| m.claim != spi) && sc.reads.iter().all(|m| m.claim != spi));
}

/// An item pressed on the waveform is shown by the results list: its bus, its layer and its row, whatever the list
/// showed and whatever stood in front of it; the layers it offers are in the order of the waveform's rows.
#[test]
fn an_item_pressed_on_the_waveform_is_found_in_the_list() {
    use wireskein_view::list::ListId;
    use wireskein_view::ribbon::{Bottom, ScreenCmd};
    use wireskein_view::search::ItemRef;
    let mut s = demo();
    let l = s.lists[0].id;
    let (i2c, uart) = (claim(&s, "i2c", "SDA"), claim(&s, "uart", "TX"));
    let layer = |s: &Session, c: usize, name: &str| {
        let ls = &s.analysis().unwrap().claims[c].layers;
        ls.iter().position(|l| l.name == name).unwrap()
    };
    let offered = |s: &mut Session, l: ListId, claim: usize| -> Vec<String> {
        let layer = 0;
        s.apply(Command::ListShow { list: l, claim, layer }).unwrap();
        s.list_pick(l).unwrap().layers.into_iter().map(|p| p.name).collect()
    };
    assert_eq!(offered(&mut s, l, uart)[..3], ["text lines", "characters", "bytes"]);
    assert_eq!(offered(&mut s, l, i2c)[..3], ["transactions", "words", "START/STOP"]);
    // the list on the I2C, narrowed, sorted and behind the channels' table: a character pressed
    s.apply(Command::ListFilter {
        list: l,
        query: "0x50".into(),
    })
    .unwrap();
    s.apply(Command::Screen(ScreenCmd::Bottom(Bottom::Channels))).unwrap();
    let chars = layer(&s, uart, "chars");
    let press = |s: &mut Session, claim, layer, row| {
        let item = ItemRef { claim, layer, row };
        s.apply(Command::SelectItem { item, from: None }).unwrap();
        item
    };
    let item = press(&mut s, uart, chars, 7);
    assert_eq!((s.lists[0].claim, s.lists[0].layer), (uart, chars));
    assert_eq!((s.item, s.screen.bottom.clone()), (Some(item), Bottom::Results));
    assert_eq!(s.take_scroll(l), Some(7));
    // a filter that has the item stays, one that leaves it out is let go
    let bytes = layer(&s, uart, "bytes");
    press(&mut s, uart, bytes, 3);
    assert_eq!((s.lists[0].layer, s.take_scroll(l)), (bytes, Some(3)));
    let hex = s.analysis().unwrap().claims[uart].layers[bytes]
        .track
        .short(3)
        .to_string();
    s.apply(Command::ListFilter {
        list: l,
        query: hex.clone(),
    })
    .unwrap();
    press(&mut s, uart, bytes, 3);
    assert_eq!(s.lists[0].filter, hex);
    assert!(s.take_scroll(l).is_some());
    s.apply(Command::ListFilter {
        list: l,
        query: "no such thing".into(),
    })
    .unwrap();
    press(&mut s, uart, bytes, 3);
    assert_eq!((s.take_scroll(l), s.lists[0].filter.as_str()), (Some(3), ""));
    // the lists folded stay folded, with the item chosen there; one told not to follow is left alone
    s.apply(Command::Screen(ScreenCmd::BottomOpen(false))).unwrap();
    press(&mut s, i2c, 0, 2);
    assert!(!s.screen.bottom_open && (s.lists[0].claim, s.lists[0].layer) == (i2c, 0));
    s.apply(Command::ListFollow { list: l, on: false }).unwrap();
    press(&mut s, uart, chars, 1);
    assert_eq!((s.lists[0].claim, s.lists[0].layer), (i2c, 0));
}

/// After its bus and its layer, a results list is told how to read them: as a table, or as text in a terminal of
/// its own that follows the list's bus; a bus without bytes cannot be read as text, and says so.
#[test]
fn a_results_list_reads_its_bus_as_a_table_or_as_text() {
    use wireskein_view::ribbon::Bottom;
    use wireskein_view::terminal::TermSource;
    let mut s = demo();
    let list = s.lists[0].id;
    let uart = claim(&s, "uart", "TX");
    s.apply(Command::ListShow {
        list,
        claim: uart,
        layer: 0,
    })
    .unwrap();
    let p = s.list_pick(list).unwrap();
    // a table at first: both sides there, each saying what it is, no terminal yet
    let modes: Vec<(&str, &str, bool, bool)> = p
        .modes
        .iter()
        .map(|m| (m.id, m.label.as_str(), m.on, m.enabled))
        .collect();
    assert_eq!(modes, [("table", "Table", true, true), ("text", "Text", false, true)]);
    assert!(p.modes.iter().all(|m| m.tip.len() > 20), "{:?}", p.modes);
    assert!(!p.text && p.term.is_none() && s.terminals.is_empty());
    // "Text" pressed: the list's own terminal, on the list's bus, and said in words
    s.apply(p.modes[1].cmd.clone()).unwrap();
    let p = s.list_pick(list).unwrap();
    assert!(p.text && p.modes[1].on && !p.modes[0].on);
    let term = p.term.expect("the list's terminal");
    assert_eq!(s.list_terminal(list), Some(term));
    let t = s.terminal(term).unwrap();
    assert_eq!((t.of_list, t.source), (Some(list), Some(TermSource::Claim(uart))));
    assert!(s.terminal_len(term) > 0, "the bus's bytes as lines");
    assert!(p.said.ends_with("— Text"), "{}", p.said);
    // its choice is the list's, kept with it
    let kept = serde_json::to_value(s.list(list).unwrap()).unwrap();
    assert_eq!(kept["text"], serde_json::json!(true));
    // another bus chosen by its chip: the same terminal follows it, where its reading has bytes; where it has
    // none, the table is shown and "Text" says why it cannot be pressed
    let sources: Vec<TermSource> = s.terminal_sources().into_iter().map(|(x, _)| x).collect();
    for b in p.buses.clone() {
        s.apply(b.cmd.clone()).unwrap();
        let q = s.list_pick(list).unwrap();
        let has = sources.contains(&TermSource::Claim(b.claim));
        assert_eq!((q.text, q.modes[1].enabled), (has, has), "{}", b.chip);
        assert_eq!(s.terminals.len(), 1, "one terminal for the list, whatever the bus");
        assert_eq!(s.terminal(term).unwrap().source, Some(TermSource::Claim(b.claim)));
        if !has {
            assert_eq!(q.modes[1].tip, "This bus's reading has no bytes to read as text");
            assert!(q.modes[0].on);
        }
    }
    // back to the table: the terminal is kept (its filter, its hex), not shown
    s.apply(Command::ListShow {
        list,
        claim: uart,
        layer: 0,
    })
    .unwrap();
    let p = s.list_pick(list).unwrap();
    s.apply(p.modes[0].cmd.clone()).unwrap();
    let p = s.list_pick(list).unwrap();
    assert!(!p.text && p.modes[0].on && s.terminals.len() == 1);
    // a terminal opened by itself is another thing: it has no list
    s.apply(Command::AddTerminal { source: None }).unwrap();
    assert_eq!(s.terminals.iter().filter(|t| t.of_list.is_none()).count(), 1);
    // a second list in text, closed: its terminal goes with it
    s.apply(Command::AddList).unwrap();
    let l2 = s.lists[1].id;
    s.apply(Command::ListShow {
        list: l2,
        claim: uart,
        layer: 0,
    })
    .unwrap();
    s.apply(Command::ListText { list: l2, on: true }).unwrap();
    assert!(s.list_terminal(l2).is_some());
    s.apply(Command::CloseList(l2)).unwrap();
    assert!(s.list_terminal(l2).is_none() && s.list_terminal(list) == Some(term));

    // the lists below say what they are for only while they have nothing to show
    assert_eq!(s.bottom_help(&Bottom::Results), "");
    assert_eq!(s.bottom_help(&Bottom::Channels), "");
    assert_eq!(s.bottom_help(&Bottom::Buses), "");
    let empty = Session::new();
    assert_eq!(
        empty.bottom_help(&Bottom::Results),
        "What the analysis read comes here, row by row. Open or capture a recording"
    );
    assert!(!empty.bottom_help(&Bottom::Buses).is_empty());
    assert!(Bottom::Channels.settings() && Bottom::Buses.settings() && !Bottom::Results.settings());
    for lang in Lang::all() {
        for b in [Bottom::Results, Bottom::Channels, Bottom::Buses, Bottom::Text] {
            let (name, tip) = (
                wireskein_view::text::tr(b.text_key(), lang),
                wireskein_view::text::tr(b.tip_key(), lang),
            );
            assert!(
                name != b.text_key() && tip != b.tip_key() && tip.chars().count() > 12,
                "{b:?}"
            );
        }
    }
}

/// An I2C bus is read in one row (docs/design.md §6), its bits on SDA's own lane. The row follows the zoom: close, each word of a
/// transaction (the address with its direction, the bytes, NAK) with S / Sr / P between them; further out a
/// transaction is one box with its summary; over the whole recording they merge into counts. The bits' row has
/// each bit read only where each has room. A press goes to the item drawn: the word, the event, the transaction.
#[test]
fn an_i2c_bus_is_a_row_that_follows_the_zoom() {
    use wireskein_view::scene::{AnnBox, LaneContent};
    let mut s = demo();
    let view = s.focus;
    let i2c = claim(&s, "i2c", "SDA");
    let layer = |s: &Session, name: &str| {
        s.analysis().unwrap().claims[i2c]
            .layers
            .iter()
            .position(|l| l.name == name)
            .unwrap()
    };
    let (tx, words, cond) = (layer(&s, "transactions"), layer(&s, "words"), layer(&s, "conditions"));
    let row = LaneKind::Ann { claim: i2c, layer: tx };
    use wireskein_view::reads::BitMark;
    let rows = |s: &mut Session| -> (Vec<AnnBox>, Vec<BitMark>) {
        let sc = s.scene(view, 7.0).unwrap();
        let of = |k: &LaneKind| {
            let l = sc.lanes.iter().find(|l| l.lane.kind == *k).unwrap();
            match &l.content {
                LaneContent::Ann(b) => b.clone(),
                c => panic!("{c:?}"),
            }
        };
        // (what was read of SDA, on its own lane)
        let bits = sc.bits.iter().find(|m| m.claim == i2c).map(|m| {
            assert_eq!(sc.lanes[m.lane].lane.label, "SDA");
            m.bits.clone()
        });
        (of(&row), bits.unwrap_or_default())
    };
    let item = |s: &Session, i: usize| *s.analysis().unwrap().claims[i2c].layers[tx].track.item(i);
    let (first, second) = (item(&s, 0), item(&s, 1));

    // 1. close (the write and the read after its repeated START across the view): their words and their events,
    // and every bit
    s.apply(Command::ShowRange {
        t0: first.s as f64 - 40.0,
        t1: second.e as f64 + 40.0,
    })
    .unwrap();
    let (one, bits) = rows(&mut s);
    let texts: Vec<&str> = one.iter().filter_map(|b| b.text.as_deref()).collect();
    assert_eq!(
        texts[..2],
        ["S", "W 0x50"],
        "the address with its direction after START: {texts:?}"
    );
    assert!(texts[2].starts_with("0x"), "then a byte: {texts:?}");
    assert!(
        texts.contains(&"R 0x50"),
        "the address again after the repeated START: {texts:?}"
    );
    assert_eq!(
        one.iter().filter(|b| b.at.is_some()).count(),
        3,
        "START, repeated START, STOP"
    );
    assert_eq!(*texts.last().unwrap(), "P", "{texts:?}");
    assert!(
        texts.iter().any(|t| t.ends_with(" NAK")),
        "the last byte read is not acknowledged: {texts:?}"
    );
    assert!(
        one.iter().all(|b| b.layer == Some(words) || b.layer == Some(cond)),
        "{one:?}"
    );
    assert!(one.windows(2).all(|w| w[0].x0 <= w[1].x0), "in order");
    let n_words = one.iter().filter(|b| b.layer == Some(words)).count();
    assert_eq!(bits.len(), 9 * n_words, "nine bits a word");
    // each where it was read: a word's first eight inside the word's box, its acknowledge at the box's end or after
    for (w, nine) in one.iter().filter(|b| b.layer == Some(words)).zip(bits.chunks(9)) {
        assert!((nine[0].x - w.x0).abs() < 1.0, "{} {}", nine[0].x, w.x0);
        assert!(nine[7].x < w.x1 && nine[8].x >= w.x1 - 1.0, "{nine:?} {w:?}");
    }
    // 0x50 written: 1010 0000 and the acknowledge
    let first_bits: String = bits[..9].iter().map(|b| b.bit.to_string()).collect();
    assert_eq!(first_bits, "101000000");
    // a press on a word chooses the word, on the START the event, and the tip says which
    let vp = s.view_by(view).unwrap().vp;
    let w0 = one.iter().find(|b| b.layer == Some(words)).unwrap();
    let t = vp.t_of((w0.x0 + w0.x1) / 2.0) as i64;
    let hit = s.ann_hit(&row, t, &vp).unwrap();
    assert_eq!((hit.layer, hit.row), (words, w0.row.unwrap()));
    let tip = s.item_tip(&w0.lane_of(&row), w0.row.unwrap()).unwrap();
    assert!(tip.starts_with("0xa0 ACK  (I2C words)"), "{tip}");
    let start = s.analysis().unwrap().claims[i2c].layers[cond].track.item(0).s;
    let hit = s.ann_hit(&row, start, &vp).unwrap();
    assert_eq!((hit.layer, hit.row), (cond, 0), "the START, before its first word");

    // 2. further out (six transactions in view): each one box, with its summary where it fits; no words, no bits
    let sixth = item(&s, 5);
    s.apply(Command::ShowRange {
        t0: first.s as f64 - 400.0,
        t1: sixth.e as f64 + 400.0,
    })
    .unwrap();
    let (one, bits) = rows(&mut s);
    assert_eq!(one.len(), 6, "{one:?}");
    assert!(
        one.iter().all(|b| b.layer.is_none() && b.at.is_none() && b.count == 1),
        "{one:?}"
    );
    assert_eq!(one[0].row, Some(0));
    let full = s.analysis().unwrap().claims[i2c].layers[tx].track.text(0).to_string();
    let short = s.analysis().unwrap().claims[i2c].layers[tx].track.short(0).to_string();
    assert!(
        one[0].text.as_ref().is_none_or(|said| *said == full || *said == short),
        "{:?}",
        one[0].text
    );
    assert!(bits.is_empty(), "the bits have no room: none is drawn");
    let vp = s.view_by(view).unwrap().vp;
    let hit = s.ann_hit(&row, first.s + 100, &vp).unwrap();
    assert_eq!((hit.layer, hit.row), (tx, 0), "a press chooses the transaction");

    // 3. the whole recording: transactions too close to tell apart are counted
    s.apply(Command::Fit).unwrap();
    s.apply(Command::Resize { width: 60.0 }).unwrap();
    let (one, bits) = rows(&mut s);
    assert!(bits.is_empty());
    assert!(one.iter().any(|b| b.row.is_none() && b.count > 1), "{one:?}");
    assert_eq!(
        one.iter().map(|b| b.count).sum::<u32>(),
        40,
        "every transaction counted"
    );
    let merged = one.iter().find(|b| b.count > 1 && b.text.is_some());
    if let Some(m) = merged {
        // (its count: a frontend writes it "×N")
        assert_eq!(m.text.as_deref(), Some(m.count.to_string().as_str()));
    }
}

/// The boxes of a claim's lane of layer `layer` in the session's view.
fn boxes(s: &mut Session, claim: usize, layer: usize) -> Vec<wireskein_view::scene::AnnBox> {
    let sc = s.scene(s.focus, 7.0).unwrap();
    let kind = LaneKind::Ann { claim, layer };
    let l = sc.lanes.iter().find(|l| l.lane.kind == kind).expect("its lane");
    match &l.content {
        wireskein_view::scene::LaneContent::Ann(b) => b.clone(),
        c => panic!("{c:?}"),
    }
}

/// An SPI bus is a row for each data line and a UART of text its text and its bytes (docs/design.md §6): each
/// follows the zoom as an I2C bus's one row does - the words or characters where they have room, what the line
/// carried in the transfer or the text line as one box where not - and a press goes to the item drawn.
#[test]
fn an_spi_bus_and_a_uart_are_two_rows_that_follow_the_zoom() {
    let mut s = demo();
    let layer = |s: &Session, c: usize, name: &str, pin: Option<&str>| {
        let ls = &s.analysis().unwrap().claims[c].layers;
        ls.iter()
            .position(|l| l.name == name && (pin.is_none() || l.pin.as_deref() == pin))
            .unwrap_or_else(|| panic!("no {name}"))
    };
    let show = |s: &mut Session, a: i64, b: i64, margin: f64| {
        let w = (b - a) as f64 * margin;
        let (t0, t1) = (a as f64 - w, b as f64 + w);
        s.apply(Command::ShowRange { t0, t1 }).unwrap();
    };

    // SPI: the lanes are the words' (one a data line), both of the same transfers
    let spi = claim(&s, "spi", "MOSI");
    let over = layer(&s, spi, "transfers", None);
    let first = *s.analysis().unwrap().claims[spi].layers[over].track.item(0);
    for line in ["MOSI", "MISO"] {
        let words = layer(&s, spi, "words", Some(line));
        let row = LaneKind::Ann {
            claim: spi,
            layer: words,
        };
        let values: Vec<String> = {
            let t = &s.analysis().unwrap().claims[spi].layers[words].track;
            t.range(first.s, first.e).map(|i| t.short(i).to_string()).collect()
        };
        assert!(values.len() > 1, "{values:?}");
        // the transfer across the view: its words
        show(&mut s, first.s, first.e, 0.1);
        let b = boxes(&mut s, spi, words);
        assert!(b.iter().all(|b| b.layer == Some(words) && b.count == 1), "{b:?}");
        let texts: Vec<String> = b.iter().filter_map(|b| b.text.clone()).collect();
        assert_eq!(texts, values.iter().map(|v| format!("0x{v}")).collect::<Vec<_>>());
        let vp = s.view_by(s.focus).unwrap().vp;
        let at = |x: f32| vp.t_of(x) as i64;
        let hit = s.ann_hit(&row, at((b[1].x0 + b[1].x1) / 2.0), &vp).unwrap();
        assert_eq!((hit.layer, hit.row), (words, b[1].row.unwrap()));
        // further out: one box a transfer, saying what this line carried
        let w = (first.e - first.s) as f64 * (1000.0 / (14.0 * values.len() as f64));
        let (t0, t1) = (first.s as f64 - 10.0, first.s as f64 - 10.0 + w);
        s.apply(Command::ShowRange { t0, t1 }).unwrap();
        let b = boxes(&mut s, spi, words);
        assert!(b.iter().all(|b| b.layer.is_none()), "{b:?}");
        assert_eq!(b[0].row, Some(0));
        let said = b[0].text.clone().expect("room for some of it");
        let whole = values.join(" ");
        assert!(
            said == whole || whole.starts_with(said.strip_suffix('…').expect("cut")),
            "{said} of {whole}"
        );
        let vp = s.view_by(s.focus).unwrap().vp;
        let hit = s.ann_hit(&row, (first.s + first.e) / 2, &vp).unwrap();
        assert_eq!((hit.layer, hit.row), (over, 0), "a press chooses the transfer");
    }

    // a UART: its text, and its bytes
    let uart = claim(&s, "uart", "TX");
    let (lines, chars) = (layer(&s, uart, "lines", None), layer(&s, uart, "chars", None));
    let line = *s.analysis().unwrap().claims[uart].layers[lines].track.item(1);
    let text = s.analysis().unwrap().claims[uart].layers[lines]
        .track
        .text(1)
        .to_string();
    show(&mut s, line.s, line.e, 0.1);
    let b = boxes(&mut s, uart, lines);
    let said: String = b
        .iter()
        .filter(|b| b.layer == Some(chars))
        .filter_map(|b| b.text.as_deref())
        .map(|t| t.trim_matches('\''))
        .filter(|t| t.chars().count() == 1)
        .collect();
    assert!(said.contains(&text), "its characters: {said} of {text}");
    // out until its characters have no room: the line, one box
    let w = (line.e - line.s) as f64 * (1000.0 / (9.0 * (text.len() + 2) as f64));
    let (t0, t1) = (line.s as f64 - 10.0, line.s as f64 - 10.0 + w);
    s.apply(Command::ShowRange { t0, t1 }).unwrap();
    let b = boxes(&mut s, uart, lines);
    let one = b
        .iter()
        .find(|b| b.row == Some(1) && b.layer.is_none())
        .expect("the line");
    // (with the end it has on the wire)
    assert_eq!(one.text, Some(format!("{text}\\r\\n")));
}

/// A row of a bus can be hidden (docs/design.md §6): a UART as its text alone. The bus's first row says how many
/// are hidden; hidden wins over the count of layers shown; a bus's last row is not hidden; what is hidden is kept
/// for the kind of bus in the layout (the file's `view/layout.json`) and carried to the next capture, in a tab of
/// its own too.
#[test]
fn a_bus_s_rows_can_be_hidden_and_stay_hidden_for_its_kind() {
    let mut s = demo();
    let uart = claim(&s, "uart", "TX");
    let rows_of = |s: &Session, c: usize| -> Vec<(String, bool, usize)> {
        s.lanes()
            .into_iter()
            .filter(|l| matches!(l.kind, LaneKind::Ann { claim, .. } if claim == c))
            .map(|l| (l.label, l.head, l.more))
            .collect()
    };
    let hide = |row: &str, hidden: bool, claim: usize| Command::HideRow {
        claim,
        row: row.into(),
        hidden,
    };
    assert_eq!(
        rows_of(&s, uart),
        [("UART".to_string(), true, 0), ("UART bytes".to_string(), false, 0)]
    );
    // the bus's rows as its details list them, a tick each
    let ticks: Vec<(String, String, bool)> = s
        .bus_rows(uart)
        .into_iter()
        .map(|r| (r.key, r.label, r.shown))
        .collect();
    assert_eq!(
        ticks,
        [
            ("lines".to_string(), "UART".to_string(), true),
            ("bytes".to_string(), "bytes".to_string(), true)
        ]
    );
    // its bytes hidden: the text alone, saying one is hidden
    s.apply(hide("bytes", true, uart)).unwrap();
    assert_eq!(rows_of(&s, uart), [("UART".to_string(), true, 1)]);
    assert_eq!(
        s.bus_rows(uart).iter().map(|r| r.shown).collect::<Vec<_>>(),
        [true, false]
    );
    // the "+1" of its first row: as written, in words, and what a press does
    let head = s
        .lanes()
        .into_iter()
        .find(|l| l.more > 0)
        .expect("the first row says so");
    let (text, said, show) = s.row_more(&head).unwrap();
    assert_eq!((text.as_str(), said.as_str()), ("+1", "Rows hidden: 1. Press to show"));
    assert_eq!(show, Command::ShowRows { claim: Some(uart) });
    let (said, eye) = s.row_eye(&head).unwrap();
    assert_eq!(said, "Hide UART");
    assert_eq!(eye, hide("lines", true, uart));
    // the last row shown of a bus is not hidden: said why
    let e = s.apply(eye).unwrap_err();
    assert!(e.contains("last row"), "{e}");
    assert_eq!(rows_of(&s, uart).len(), 1);
    // hidden wins over the count of layers, which is of the rows before any is hidden: one counted, the text's, none
    // of those counted is hidden; more counted, the bytes stay hidden
    for (n, more) in [(1, 0), (4, 1), (3, 1)] {
        s.apply(Command::SetAnnLayers(n)).unwrap();
        assert_eq!(rows_of(&s, uart), [("UART".to_string(), true, more)], "{n} counted");
    }
    // another bus is as it was; a data line of an SPI bus hidden leaves the other's row
    let spi = claim(&s, "spi", "MOSI");
    assert_eq!(rows_of(&s, spi).len(), 3);
    let miso = s.lanes().into_iter().find(|l| l.label == "SPI MISO").unwrap();
    assert_eq!(s.row_eye(&miso).unwrap().0, "Hide SPI MISO");
    let of_spi = wireskein_view::rows::lines_of(&s.analysis().unwrap().claims[spi]);
    s.apply(hide(&miso.row, true, spi)).unwrap();
    let left = [
        ("SPI MOSI".to_string(), true, 0),
        ("SPI NOR flash".to_string(), true, 1),
    ];
    assert_eq!(rows_of(&s, spi), left);
    // the other UART (RX, another line) has its rows: hidden is by the bus's protocol and lines
    let rx = claim(&s, "uart", "RX");
    assert_eq!(rows_of(&s, rx).len(), 2);
    // kept in the layout as the file has it (`view/layout.json`), and read back
    let json = serde_json::to_value(&s.layout).unwrap();
    assert_eq!(
        json["hidden_rows"],
        serde_json::json!([
            {"protocol": "uart", "lines": ["TX"], "rows": ["bytes"]},
            {"protocol": "spi", "lines": of_spi, "rows": [miso.row]}
        ])
    );
    let back: wireskein_view::layout::Layout = serde_json::from_value(json).unwrap();
    assert_eq!(back.hidden_rows, s.layout.hidden_rows);
    // a layout of before has none
    let mut old = serde_json::to_value(&s.layout).unwrap();
    old.as_object_mut().unwrap().remove("hidden_rows");
    let old: wireskein_view::layout::Layout = serde_json::from_value(old).unwrap();
    assert!(old.hidden_rows.is_empty());

    // the next capture, in a tab of its own: the same kind of bus has the same rows hidden there
    s.capture_in_tab = true;
    assert_eq!(
        s.apply(Command::Capture(K::Start)).unwrap(),
        wireskein_view::Outcome::Ui(wireskein_view::command::UiAction::CaptureInTab)
    );
    let h = s.take_capture_handoff().expect("handed over");
    assert_eq!(h.rows, s.layout.hidden_rows);
    let mut two = Session::new();
    two.ask_unsaved = false;
    two.set_capture_registry(wireskein_capture::Registry::new().with(Box::new(wireskein_capture::demo_now::DemoNow)));
    two.apply(Command::Capture(K::StartFrom(Box::new(h)))).unwrap();
    for _ in 0..8 {
        if two.doc.is_some() {
            break;
        }
        two.step_capture_tasks();
    }
    two.apply(Command::Resize { width: 1000.0 }).unwrap();
    while two.step_jobs(1 << 12) {}
    assert!(two.analysis().is_some_and(|a| a.error.is_none()));
    let uart2 = claim(&two, "uart", "TX");
    assert_eq!(rows_of(&two, uart2), [("UART".to_string(), true, 1)]);
    assert_eq!(rows_of(&two, claim(&two, "spi", "MOSI")), left);

    // shown again: the bus's, then every bus's
    s.apply(Command::ShowRows { claim: Some(uart) }).unwrap();
    assert_eq!(rows_of(&s, uart).len(), 2);
    assert_eq!(rows_of(&s, spi).len(), 2);
    assert_eq!(
        s.command_for("lanes.rows_show"),
        Some(Command::ShowRows { claim: None })
    );
    s.apply(Command::ShowRows { claim: None }).unwrap();
    assert_eq!(rows_of(&s, spi).len(), 3);
    assert!(s.layout.hidden_rows.is_empty() && s.command_for("lanes.rows_show").is_none());

    // the menu over a bus's row hides it
    let view = s.focus;
    let mut y = 0.0;
    let mut at = None;
    for l in s.lanes() {
        if l.label == "SPI MISO" {
            at = s.place_at(view, 100.0, y + 1.0);
        }
        y += l.height;
    }
    let at = at.expect("the MISO's row");
    assert!(at.row.is_some_and(|(c, _)| c == spi));
    let menu = s.wave_menu(Some(at));
    let item = menu
        .items
        .iter()
        .find(|i| i.id == "lanes.row_hide")
        .expect("in the menu");
    assert_eq!(item.label, "Hide this row of the bus");
    assert_eq!(item.cmd, Some(hide(&miso.row, true, spi)));
    // (off a bus's row: not in the menu)
    let off = s.place_at(view, 100.0, 1.0).unwrap();
    assert!(off.row.is_none() && s.wave_menu(Some(off)).items.iter().all(|i| i.id != "lanes.row_hide"));
}

/// What is chosen keeps the zoom: pressed on the waveform it was seen there, and a START has no width to zoom to. A row
/// of a list too narrow to see is zoomed to.
#[test]
fn an_item_chosen_keeps_the_zoom() {
    use wireskein_view::search::ItemRef;
    let mut s = demo();
    let l = s.lists[0].id;
    let i2c = claim(&s, "i2c", "SDA");
    let layer = |s: &Session, name: &str| {
        let ls = &s.analysis().unwrap().claims[i2c].layers;
        ls.iter().position(|l| l.name == name).unwrap()
    };
    let (ends, words) = (layer(&s, "conditions"), layer(&s, "words"));
    let mut tpp = |layer, from| {
        s.apply(Command::Fit).unwrap();
        let was = s.view().vp.tpp;
        let item = ItemRef {
            claim: i2c,
            layer,
            row: 2,
        };
        s.apply(Command::SelectItem { item, from }).unwrap();
        s.view().vp.tpp / was
    };
    assert_eq!(tpp(ends, None), 1.0);
    assert_eq!(tpp(ends, Some(l)), 1.0);
    assert_eq!(tpp(words, None), 1.0);
    assert!(tpp(words, Some(l)) < 0.5);
}
