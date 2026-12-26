//! The waveform alone as a picture (`wireskein_view::picture`): from a file, and of what a view shows.
#![cfg(feature = "native")]

use std::path::Path;
use wireskein_view::command::Command;
use wireskein_view::picture::{Look, Request, Theme, file};
use wireskein_view::{Document, Lang, Outcome, Session};

const FILE: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../tests/data/examples/mixed-1.wireskein"
);

fn ask(theme: Theme) -> Request<'static> {
    Request {
        path: Path::new(FILE),
        part: 0,
        from: Some("1.1ms"),
        to: Some("1.3ms"),
        lines: vec!["D2".into(), "D1".into()],
        plain: false,
        lang: Lang::En,
        look: Look {
            theme,
            ..Look::default()
        },
    }
}

/// The colours a drawing names (`#rrggbb`).
fn colours(t: &str) -> std::collections::BTreeSet<&str> {
    t.match_indices('#').map(|(i, _)| &t[i + 1..i + 7]).collect()
}

#[test]
fn a_file_as_a_picture() {
    let t = file(&ask(Theme::Mono)).unwrap();
    assert!(t.starts_with("<svg ") && t.ends_with("</svg>\n"));
    // for print: greys only, the waves black
    for c in colours(&t) {
        assert!(c[0..2] == c[2..4] && c[2..4] == c[4..6], "{c} is a colour");
    }
    assert!(t.contains("<path fill=\"#000000\" d="));
    // the lines asked, in their order, and no other
    let at = |n: &str| t.find(&format!(">{n}<"));
    assert!(at("D2").unwrap() < at("D1").unwrap());
    assert!(at("D0").is_none() && at("D5").is_none());
    // the bus on them is read; as captured without it
    assert!(t.contains("I2C"));
    let plain = file(&Request {
        plain: true,
        ..ask(Theme::Mono)
    })
    .unwrap();
    assert!(!plain.contains("I2C"));
    assert!(at("D2").is_some() && plain.len() < t.len());
}

/// The bits read are written on the data line where a bit has room, and none where none has.
#[test]
fn the_bits_are_in_a_picture_where_they_have_room() {
    let bits = |from, to| {
        let t = file(&Request {
            from,
            to,
            ..ask(Theme::Light)
        })
        .unwrap();
        assert!(t.contains("I2C"));
        t.contains(">1</text>") && t.contains(">0</text>")
    };
    assert!(bits(Some("1.13ms"), Some("1.17ms")));
    assert!(!bits(None, None));
}

#[test]
fn what_cannot_be_drawn_is_said() {
    let bad = |r: Request| file(&r).unwrap_err();
    let e = bad(Request {
        lines: vec!["XX".into()],
        ..ask(Theme::Light)
    });
    assert!(e.contains("XX") && e.contains("D0"), "{e}");
    assert!(
        bad(Request {
            from: Some("soon"),
            ..ask(Theme::Light)
        })
        .contains("soon")
    );
    assert!(
        bad(Request {
            to: Some("1ms"),
            ..ask(Theme::Light)
        })
        .contains("empty range")
    );
}

/// The app's: what the view shows, in each look; the session is as it was after it.
#[test]
fn a_view_as_a_picture() {
    let mut s = Session::new();
    assert!(
        s.apply(Command::ExportPicture { theme: Theme::Dark }).is_err(),
        "nothing open"
    );
    s.open(Document::open_path(Path::new(FILE), 0).unwrap());
    let before = (s.views.len(), s.focus, s.views[0].vp, s.layout.clone());
    let mut seen = vec![];
    for id in ["export.svg_light", "export.svg_dark", "export.svg_mono"] {
        let c = s.command_for(id).unwrap();
        let Outcome::Text { name, mime, text } = s.apply(c).unwrap() else {
            panic!()
        };
        assert_eq!((name.as_str(), mime), ("mixed-1.svg", "image/svg+xml"));
        seen.push(text);
    }
    // on white, on black, on white
    for (t, bg) in seen
        .iter()
        .zip([".f0{fill:#fbfbfc}", ".f0{fill:#15171c}", ".f0{fill:#ffffff}"])
    {
        assert!(t.contains(bg), "{bg}");
    }
    assert_eq!(before, (s.views.len(), s.focus, s.views[0].vp, s.layout.clone()));
}
