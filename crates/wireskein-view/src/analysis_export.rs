//! The analysis of the part shown written out, as the command line writes it: the whole document (`wireskein-analysis/1`,
//! `wireskein analyze --mode all`'s; a decode's when the buses were asked for by hand), or the annotation rows
//! (`wireskein-annotations/1`, `wireskein annotate`'s) for the recording's `decode/annotations.json`
//! (`annotate --save`). A job ([`ExportWork`]): the analysis is made again from the part's lines with the hints in use,
//! where the session's analysis keeps only what the screen needs. On the web it runs in the engine's worker
//! (`Document::job_document` of `{"export": ...}`), its text coming back as a JSON string.
//!
//! The protocol tables written in the app (`crate::drafts`, in the hints as `drafts::HINTS_KEY`, taken out before
//! the engine) are run on both as on the analysis shown (`drafts::run_on`): their layers on the buses they hold on,
//! the buses raised, their relations on a UART pair; as `wireskein --definitions DIR analyze` / `annotate` give a
//! directory's (the document's `hints` without them, its parts without the app's `tables`).

use crate::job::{JobControl, JobOutput, PartInput, Work};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};
use std::sync::Arc;
use wireskein_io::j::J;
use wireskein_io::write::j_of;

/// What is written.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ExportWhat {
    /// the analysis document, to save as a file
    Analysis,
    /// the annotation rows, into the recording (`decode/annotations.json`)
    Annotations,
    /// the marker segment tree (`wireskein segments --results --events`), to save as a file
    Segments,
}

/// The file a recording came from, for its SHA-256 and the annotations it holds already.
#[derive(Clone)]
pub enum FileOf {
    #[cfg(feature = "native")]
    Path(std::path::PathBuf),
    Bytes(Arc<Vec<u8>>),
    /// none (a capture in memory)
    None,
}

/// The part's analysis made into a document's text.
pub struct ExportWork {
    pub what: ExportWhat,
    pub input: PartInput,
    /// the hints analyze is told (`device_dirs` among them, and the protocol tables written in the app)
    pub hints: Value,
    /// a decode's spec: the buses asked for by hand (the analysis shown is theirs)
    pub spec: Option<Value>,
    /// the document's `capture` but its `sha256`
    pub capture: Map<String, Value>,
    pub file: FileOf,
    /// the part's keys (`part`, `ticks`, `parts`, `tick0`, its meta's)
    pub head: Map<String, Value>,
    /// the file has more than one part (annotation rows name theirs)
    pub several: bool,
    /// the file's parts this part is (a run of parts joined: its first and last)
    pub span: (usize, usize),
    pub out: Option<Result<String, String>>,
}

impl ExportWork {
    /// What it does as a value (`Work::request`): `{"export": {"what", "hints", "spec"}}`.
    pub fn request_of(what: ExportWhat, hints: &Value, spec: Option<&Value>) -> Value {
        json!({"export": {"what": what, "hints": hints, "spec": spec}})
    }

    fn sha256(&self) -> Value {
        match &self.file {
            #[cfg(feature = "native")]
            FileOf::Path(p) => wireskein_analysis::sha256_of(p).map(Value::from).unwrap_or(Value::Null),
            FileOf::Bytes(b) => Value::from(wireskein_analysis::sha256_bytes(b)),
            FileOf::None => Value::Null,
        }
    }

    fn capture_doc(&self) -> Value {
        let mut c = Map::new();
        for (k, v) in &self.capture {
            c.insert(k.clone(), v.clone());
            if k == "file" {
                c.insert("sha256".into(), self.sha256());
            }
        }
        Value::Object(c)
    }

    /// The hints as the document gives them: as asked, without the directories of packs and the packs given as
    /// texts (null: none).
    fn hints_doc(&self) -> Value {
        match &self.hints {
            Value::Object(m) => {
                let m: Map<String, Value> = m
                    .iter()
                    .filter(|(k, _)| {
                        !matches!(
                            k.as_str(),
                            "device_dirs"
                                | "device_packs"
                                | crate::drafts::HINTS_KEY
                                | crate::drafts::DIALECTS_KEY
                                | crate::drafts::STREAM_KEY
                                | crate::drafts::SEGMENT_KEY
                        )
                    })
                    .map(|(k, v)| (k.clone(), v.clone()))
                    .collect();
                if m.is_empty() { Value::Null } else { Value::Object(m) }
            }
            _ => Value::Null,
        }
    }

    /// The hints the engine is told, and the protocol tables run after it.
    fn engine_hints(&self) -> (Value, Vec<crate::hints::DefinitionFile>) {
        let mut h = self.hints.clone();
        let t = crate::drafts::take_tables(&mut h);
        // the marker dialects' segments are not in what is written out (`wireskein segments`'s), nor is the analysis
        // of one segment (the part's whole analysis is written)
        crate::drafts::take_dialects(&mut h);
        crate::drafts::take_stream(&mut h);
        crate::drafts::take_segment(&mut h);
        (h, t)
    }

    /// The document's text.
    pub fn document(&self) -> Result<String, String> {
        match (self.what, &self.spec) {
            (ExportWhat::Analysis, Some(spec)) => self.decode_doc(spec),
            (ExportWhat::Analysis, None) => self.analysis_doc(),
            (ExportWhat::Annotations, _) => self.annotations_doc(),
            (ExportWhat::Segments, _) => self.segments_doc(),
        }
    }

    /// The marker segment tree as `wireskein --definitions DIR segments --results --events [--markers ...]` gives it:
    /// the part analysed again from its lines (the protocol tables run on it: `wireskein_analysis::analyze_full`),
    /// its marker stream found with WireSkein's `heading` and the dialects in use (the one chosen, `MarkerStream`),
    /// described (`segments::describe`: each segment's times, marker line, problems, events and what was read in it).
    fn segments_doc(&self) -> Result<String, String> {
        use wireskein_analysis::segments;
        let p = &self.input;
        let mut h = self.hints.clone();
        let dialects = crate::drafts::take_dialects(&mut h);
        let stream = crate::drafts::take_stream(&mut h);
        crate::drafts::take_segment(&mut h);
        let chans: Vec<wireskein_core::Channel> = p
            .lines
            .iter()
            .map(|l| wireskein_core::Channel::new(&l.name, l.initial, &l.edges))
            .collect();
        let view = wireskein_core::View::new(p.tick_hz, p.n_ticks, chans)?;
        // (the tables in the hints by the core's key, the same as the app's: run after the engine)
        let (claims, _) = wireskein_analysis::analyze_full(&view, &h);
        let ds = segments::dialects(&crate::drafts::dialects_value(&dialects))?;
        let us = segments::uarts(&claims);
        let hint = stream.map(|s| s.hint());
        let f = segments::find(&us, &ds, p.tick_hz, p.n_ticks, hint.as_ref())
            .ok_or("no marker stream found (give --markers)")?;
        Ok(segments::describe(&claims, &p.lines, p.tick_hz, p.n_ticks, &f, &ds, true, true).dumps())
    }

    fn analysis_doc(&self) -> Result<String, String> {
        #[cfg(not(target_family = "wasm"))]
        let t0 = std::time::Instant::now();
        let p = &self.input;
        let (hints_in, tables) = self.engine_hints();
        let total: u64 = p.lines.iter().map(|l| l.edges.len() as u64).sum();
        let mut part = self.head.clone();
        let mut whole: Option<Vec<wireskein_io::Line>> = None;
        let mut read = false;
        if total > crate::job::SPLIT_ABOVE {
            let mut src = wireskein_io::stream::MemSource::new(&p.lines, p.n_ticks);
            let gf = crate::job::glitch_filter_of(&p.meta);
            match wireskein_analysis::split::analyze(
                &mut src,
                p.tick_hz,
                &hints_in,
                &wireskein_analysis::split::Options::default(),
                None,
                &p.head(),
                gf.as_ref(),
                "protocol",
                &p.volts,
            )? {
                wireskein_analysis::split::Split::Pieces(claims, sp, findings, does) => {
                    if !does.is_empty() || claims.is_empty() {
                        part.insert("other_lines".into(), Value::Array(does));
                    }
                    part.insert("claims".into(), Value::Array(claims));
                    part.insert("split".into(), sp);
                    part.insert("findings".into(), Value::Array(findings));
                    read = true;
                }
                wireskein_analysis::split::Split::Whole(ls) => whole = Some(ls),
            }
        }
        if !read {
            let lines: &[wireskein_io::Line] = whole.as_deref().unwrap_or(&p.lines);
            let (claims, relations, mut findings) = wireskein_analysis::analyze_found(
                lines,
                &p.volts,
                p.tick_hz,
                p.n_ticks,
                &hints_in,
                &wireskein_analysis::Shape::of("all"),
            )?;
            let does = wireskein_analysis::other_lines::of(
                lines,
                &[],
                None,
                &wireskein_analysis::other_lines::used(&claims),
                p.tick_hz,
            );
            wireskein_analysis::findings::of_other_lines(&does, lines, p.tick_hz, &mut findings);
            if !does.is_empty() || claims.is_empty() {
                part.insert("other_lines".into(), Value::Array(does));
            }
            part.insert("claims".into(), Value::Array(claims));
            if !relations.is_empty() {
                part.insert("relations".into(), Value::Array(relations));
            }
            part.insert("findings".into(), Value::Array(findings));
        }
        let hints = self.hints_doc();
        let mut doc = json!({"format": wireskein_analysis::FORMAT, "wireskein": env!("CARGO_PKG_VERSION"),
                             "hints": hints, "capture": self.capture_doc(), "parts": [part]});
        if !tables.is_empty() {
            let pr = crate::drafts::provider();
            crate::drafts::run_on(&mut doc, &tables, p.tick_hz, pr.as_deref());
            let part = &mut doc["parts"][0];
            if let Some(m) = part.as_object_mut() {
                m.remove("tables");
            }
            // a relation as the command line writes it (Python's export: no "user")
            for r in part["relations"].as_array_mut().into_iter().flatten() {
                if let Some(m) = r.as_object_mut() {
                    m.remove("user");
                }
            }
        }
        #[allow(unused_mut)]
        let mut out = wireskein_analysis::order::analysis(&doc, Some(&j_of(&hints)));
        #[cfg(not(target_family = "wasm"))]
        out.set(
            "analysis_seconds",
            J::Float((t0.elapsed().as_secs_f64() * 1e3).round() / 1e3),
        );
        Ok(out.dumps())
    }

    fn decode_doc(&self, spec: &Value) -> Result<String, String> {
        let p = &self.input;
        let spec = wireskein_analysis::decode::Spec::of(spec)?;
        let gf = crate::job::glitch_filter_of(&p.meta);
        let part =
            wireskein_analysis::decode::part(&p.lines, p.tick_hz, p.n_ticks, &spec, &self.head, false, gf.as_ref())?;
        let doc = json!({"format": wireskein_analysis::FORMAT, "wireskein": env!("CARGO_PKG_VERSION"),
                         "spec": spec.doc(), "capture": self.capture_doc(), "parts": [Value::Object(part)]});
        Ok(wireskein_analysis::order::decoding(&doc, Some(&spec.doc_j()), &[]).dumps())
    }

    /// The annotations entry the file holds now (its rows), if any.
    fn rows_held(&self) -> Vec<J> {
        let entry = wireskein_analysis::annotate::ENTRY;
        let data: Option<Vec<u8>> = match &self.file {
            #[cfg(feature = "native")]
            FileOf::Path(p) => wireskein_io::markers::entries(p, entry)
                .ok()
                .and_then(|v| v.into_iter().find(|(n, _)| n == entry).map(|(_, d)| d)),
            FileOf::Bytes(b) => wireskein_io::wsk::entry(&b[..], entry).ok(),
            FileOf::None => None,
        };
        data.and_then(|d| J::parse(&String::from_utf8_lossy(&d)).ok())
            .filter(|d| d.get("format").s() == Some(wireskein_analysis::annotate::FORMAT))
            .map(|d| d.get("rows").list().to_vec())
            .unwrap_or_default()
    }

    fn annotations_doc(&self) -> Result<String, String> {
        let p = &self.input;
        let lines: &[wireskein_io::Line] = &p.lines;
        let chans: Vec<wireskein_core::Channel> = lines
            .iter()
            .map(|l| wireskein_core::Channel::new(&l.name, l.initial, &l.edges))
            .collect();
        let view = wireskein_core::View::new(p.tick_hz, p.n_ticks, chans)?;
        let (hints_in, tables) = self.engine_hints();
        let (claims, relations) = wireskein_core::analyze_full(&view, &hints_in);
        // the claims as `analyze --mode all` gives them, their layers in the order the core wrote them (the highest
        // layer with times is the last), as `annotate` reads them
        let docs: Vec<Value> = claims
            .iter()
            .map(|c| wireskein_analysis::claim_doc(c, "all", lines, p.tick_hz, p.n_ticks, None, false))
            .collect();
        let mut claims: Vec<J> = claims
            .iter()
            .zip(&docs)
            .map(|(c, doc)| {
                let mut d = j_of(doc);
                if let Ok(lay) = J::parse(c.layers.get()) {
                    d.set("layers", lay);
                }
                d
            })
            .collect();
        let mut relations: Vec<J> = relations.iter().map(j_of).collect();
        if !tables.is_empty() {
            // the tables run on the claims as the analysis shown has them; their layers after the core's (the
            // highest), their relations after the pairs'
            let mut doc = json!({"parts": [{"claims": docs, "relations": []}]});
            let pr = crate::drafts::provider();
            crate::drafts::run_on(&mut doc, &tables, p.tick_hz, pr.as_deref());
            let part = &doc["parts"][0];
            for (d, c) in claims.iter_mut().zip(part["claims"].as_array().into_iter().flatten()) {
                // the bus raised by them (its score, margin and verdict), the row's
                for k in ["score", "margin", "verdict"] {
                    if let Some(v) = c.get(k) {
                        d.set(k, j_of(v));
                    }
                }
                for k in tables_layers(&tables) {
                    if let (Some(v), Some(lay)) = (c["layers"].get(&k), d.get_mut("layers")) {
                        lay.set(&k, j_of(v));
                    }
                }
            }
            relations.extend(part["relations"].as_array().into_iter().flatten().map(j_of));
        }
        let got = wireskein_analysis::annotate::rows_of(&claims, &relations);
        let rows = if !self.several {
            got
        } else {
            // this part's rows in place of those the file held for it; the other parts' kept
            let starts: Vec<(usize, i64)> = p
                .meta
                .get("part_starts")
                .and_then(|v| v.as_array())
                .map_or(vec![], |a| {
                    a.iter()
                        .filter_map(|x| Some((x.get(0)?.as_u64()? as usize, x.get(1)?.as_i64()?)))
                        .collect()
                });
            let (a, b) = self.span;
            let mut rows: Vec<J> = self
                .rows_held()
                .into_iter()
                .filter(|r| r.get("part").i().is_none_or(|k| k < a as i64 || k > b as i64))
                .collect();
            for r in &got {
                rows.extend(wireskein_analysis::annotate::per_part(r, &starts, a, None));
            }
            rows
        };
        let source = format!("wireskein {} analyze", env!("CARGO_PKG_VERSION"));
        let doc = J::Dict(vec![
            ("format".into(), J::from(wireskein_analysis::annotate::FORMAT)),
            ("source".into(), J::from(source.as_str())),
            ("rows".into(), J::List(rows)),
        ]);
        Ok(doc.dumps())
    }
}

/// The names of the protocol tables among the drafts (the layers they add).
fn tables_layers(tables: &[crate::hints::DefinitionFile]) -> Vec<String> {
    tables
        .iter()
        .filter_map(|t| match crate::drafts::check(&t.path, &t.text) {
            Ok(crate::drafts::DraftKind::Protocol { name, .. }) => Some(name),
            _ => None,
        })
        .collect()
}

impl Work for ExportWork {
    fn step(&mut self, _ctl: &JobControl) -> bool {
        self.out = Some(self.document());
        false
    }
    fn request(&self) -> Option<Value> {
        Some(
            self.input
                .with(ExportWork::request_of(self.what, &self.hints, self.spec.as_ref())),
        )
    }
    fn finish(self: Box<Self>) -> JobOutput {
        JobOutput::Export {
            what: self.what,
            text: self.out.unwrap_or_else(|| Err("not run".into())),
        }
    }
}
