//! `image` (Python's `wireskein image`): a recording's waveform alone as an SVG picture, drawn by the apps' core
//! (`wireskein_view::picture`); the same bytes from both command lines.

use crate::{Args, Takes, fail, usage_error};
use std::path::Path;
use std::process::ExitCode;
use wireskein_view::Lang;
use wireskein_view::picture::{Look, Request, Theme, file};

pub fn image(args: &[String]) -> ExitCode {
    let takes = Takes {
        values: &[
            "-o", "--part", "--from", "--to", "--lines", "--width", "--height", "--theme", "--lang",
        ],
        flags: &["--plain"],
        lists: &[],
    };
    let mut a = match Args::parse(args, &takes) {
        Ok(a) => a,
        Err(e) => return usage_error("image", &e),
    };
    a.pos.extend(a.get("-o").map(String::from)); // (the file to write: last, or as -o OUT.svg)
    let [path, out] = a.pos.as_slice() else {
        return usage_error("image", "give FILE (one) and OUT.svg");
    };
    if let Some(why) = crate::no_place(out) {
        return usage_error("image", &format!("argument -o/--output/--out: {why}"));
    }
    if let Some(kind) = other_picture(out) {
        return usage_error(
            "image",
            &format!("argument -o/--output/--out: {out}: the picture is an SVG, not a {kind}"),
        );
    }
    let part = match a.get("--part").map(|v| v.parse::<usize>()) {
        None => 0,
        Some(Ok(k)) => k,
        Some(Err(_)) => return usage_error("image", "argument --part: invalid int value"),
    };
    let mut look = Look::default();
    for opt in ["--width", "--height"] {
        match a.get(opt).map(|v| (v, v.parse::<f32>())) {
            None => {}
            Some((_, Ok(x))) if x.is_finite() && x > 0.0 => {
                if opt == "--width" {
                    look.width = x
                } else {
                    look.height = Some(x)
                }
            }
            Some((v, _)) => {
                return usage_error(
                    "image",
                    &format!("argument {opt}: {v}: a number of px over 0 is needed"),
                );
            }
        }
    }
    if let Some(t) = a.get("--theme") {
        match Theme::named(t) {
            Some(t) => look.theme = t,
            None => {
                return usage_error(
                    "image",
                    "argument --theme: invalid choice (choose from light, dark, mono, auto)",
                );
            }
        }
    }
    let lang = match a.get("--lang") {
        None | Some("en") => Lang::En,
        Some("ja") => Lang::Ja,
        Some(_) => return usage_error("image", "argument --lang: invalid choice (choose from en, ja)"),
    };
    let r = Request {
        path: Path::new(path),
        part,
        from: a.get("--from"),
        to: a.get("--to"),
        lines: a.get("--lines").map(names).unwrap_or_default(),
        plain: a.has("--plain"),
        lang,
        look,
    };
    match file(&r) {
        Ok(t) if out == "-" => {
            print!("{t}");
            ExitCode::SUCCESS
        }
        Ok(t) => match std::fs::write(out, t) {
            Ok(()) => ExitCode::SUCCESS,
            Err(e) => fail("image", &format!("{out}: {e}")),
        },
        Err(e) => fail("image", &e),
    }
}

/// The kind of picture a file's name says, if it is one this does not write.
fn other_picture(out: &str) -> Option<String> {
    let kind = Path::new(out).extension()?.to_str()?.to_uppercase();
    ["PNG", "JPG", "JPEG", "GIF", "PDF", "WEBP", "BMP"]
        .contains(&kind.as_str())
        .then_some(kind)
}

fn names(v: &str) -> Vec<String> {
    v.split(',')
        .map(str::trim)
        .filter(|x| !x.is_empty())
        .map(String::from)
        .collect()
}
