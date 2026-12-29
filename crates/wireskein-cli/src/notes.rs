//! `note` and `attach`: an entry appended to a WireSkein file's log, a free-form file stored in it (Python's
//! `wireskein note` / `wireskein attach`, `_fileformat.note` / `attach`).

use crate::{Args, Takes, fail, usage_error};
use std::path::Path;
use std::process::ExitCode;
use wireskein_io::attach::{self, FileError};
use wireskein_io::j::J;

/// `wireskein note FILE TEXT [--json] [--kind K]`: the note's number printed.
pub fn note(args: &[String]) -> ExitCode {
    let takes = Takes {
        values: &["--kind"],
        flags: &["--json"],
        lists: &[],
    };
    let a = match Args::parse(args, &takes) {
        Ok(a) => a,
        Err(e) => return usage_error("note", &e),
    };
    let [file, text] = a.pos.as_slice() else {
        return usage_error("note", "give FILE and TEXT");
    };
    let content = if a.has("--json") {
        match J::parse(text) {
            Ok(v) => v,
            Err(e) => return fail("note", &format!("JSONDecodeError: {e}")),
        }
    } else {
        J::from(text.as_str())
    };
    let fields: Vec<(String, J)> = a
        .get("--kind")
        .filter(|k| !k.is_empty())
        .map(|k| ("kind".to_string(), J::from(k)))
        .into_iter()
        .collect();
    if wireskein_io::sniff_path(Path::new(file)).is_none() {
        return fail("note", &format!("{file}: {}", wireskein_io::not_known(Path::new(file))));
    }
    match attach::note(Path::new(file), &content, &fields) {
        Ok(n) => {
            println!("{n}");
            ExitCode::SUCCESS
        }
        Err(e) => fail("note", &py_error(&e, file)),
    }
}

/// `wireskein attach FILE NAME [SRC | --text TEXT] [--replace]`.
pub fn attach(args: &[String]) -> ExitCode {
    let takes = Takes {
        values: &["--text"],
        flags: &["--replace"],
        lists: &[],
    };
    let a = match Args::parse(args, &takes) {
        Ok(a) => a,
        Err(e) => return usage_error("attach", &e),
    };
    let (file, name, src) = match a.pos.as_slice() {
        // (the file alone: kept under its own name)
        [f, n] if a.get("--text").is_none() => match Path::new(n).file_name().filter(|_| Path::new(n).is_file()) {
            Some(own) => (f, own.to_string_lossy().into_owned(), Some(n)),
            None => {
                return fail(
                    "attach",
                    &format!("{n}: no such file: give the file to store, or --text TEXT"),
                );
            }
        },
        [f, n] => (f, n.clone(), None),
        [f, n, s] => (f, n.clone(), Some(s)),
        _ => return usage_error("attach", "give FILE, NAME and SRC or --text"),
    };
    let data = match (src, a.get("--text")) {
        (Some(s), None) => match std::fs::read(s) {
            Ok(d) => d,
            Err(e) => {
                let why = wireskein_io::not_read_at(Path::new(s)).map_or(e.to_string(), |w| w.to_string());
                return fail("attach", &format!("{s}: {why}"));
            }
        },
        (None, Some(t)) => t.as_bytes().to_vec(),
        _ => return fail("attach", "give SRC (a file) or --text, not both"),
    };
    if wireskein_io::sniff_path(Path::new(file)).is_none() {
        return fail(
            "attach",
            &format!("{file}: {}", wireskein_io::not_known(Path::new(file))),
        );
    }
    match attach::attach(Path::new(file), &name, &data, a.has("--replace")) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => fail("attach", &py_error(&e, file)),
    }
}

/// An error in words, as Python's command line says it (`cli._added_to`); file: the recording asked for.
fn py_error(e: &FileError, file: &str) -> String {
    match e {
        FileError::Exists(m) => m.replace(
            "exists (replace=True to overwrite)",
            "is there already (--replace puts the new one in its place)",
        ),
        FileError::Os(m) if m.starts_with("[Errno 13]") => format!("{file}: not allowed to write it"),
        FileError::Os(m) => format!("OSError: {m}"),
        FileError::NotFound(_) => format!("{file}: no such file"),
        FileError::BadZip(_) => format!("{file}: not a WireSkein file (no {})", wireskein_io::wsk::IDENT),
        FileError::Invalid(m) => m.clone(),
    }
}
