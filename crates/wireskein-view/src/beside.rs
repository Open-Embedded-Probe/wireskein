//! The recordings of the devices captured at the same time as the one open (`capture::Settings::also`): every one of
//! them under it, on its time (`Document::beside`). Nothing is compared, as a compared recording is (`compare`): other
//! devices took other lines, so each shows its lines as its own file says, and no difference is looked for.
//!
//! They are the open recording's: they go with it when another is opened, are cut with it and come back with it. One
//! opened from a disk brings those its capture wrote beside it (`run.wireskein`: `run.ppk2.wireskein`), told by the
//! alignment to it that they hold. Files opened together are told by it too, whatever their names
//! (`wireskein_io::alignment::sets`, `Command::OpenBeside`).

use crate::Session;
use crate::compare::{AlignBy, Reference};
use crate::document::Document;
use crate::job::Job;
use crate::session::{Delivery, Outcome};

/// So many at most are found beside a file.
#[cfg(feature = "native")]
const MOST: usize = 16;

impl Document {
    /// Whether one captured with it was moved by hand and its file does not have it yet.
    pub fn beside_moved(&self) -> bool {
        self.keeps_beside() && self.beside.iter().any(moved)
    }
    /// Whether where they are can be kept: their files name it by its own file and its id.
    fn keeps_beside(&self) -> bool {
        use crate::document::Source;
        let file = match self.source {
            #[cfg(feature = "native")]
            Source::Path(_) => true,
            Source::Bytes { .. } => true,
            _ => false,
        };
        file && self.capture_id.is_some()
    }
}

fn moved(r: &Reference) -> bool {
    matches!(r.asked, AlignBy::Offset { .. })
}

/// What is still to be worked out of one: its lines' summaries and its analysis.
fn jobs_of(d: &Document) -> Vec<Job> {
    let first = d.lines.iter().position(|l| l.lod().built_until < d.n_ticks);
    let mut jobs = first.map(|k| d.summary_jobs_from(k)).unwrap_or_default();
    if d.analysis.is_none() {
        jobs.push(d.analysis_job(serde_json::json!({})));
    }
    jobs
}

/// The files beside `path` that a capture of several devices wrote with it (`wireskein_capture::together::beside`).
#[cfg(feature = "native")]
fn written_with(path: &std::path::Path) -> Vec<std::path::PathBuf> {
    let Some(stem) = path.file_stem().map(|s| format!("{}.", s.to_string_lossy())) else {
        return vec![];
    };
    let dir = match path.parent() {
        Some(d) if !d.as_os_str().is_empty() => d,
        _ => std::path::Path::new("."),
    };
    let there = std::fs::read_dir(dir).into_iter().flatten().flatten();
    let mut files: Vec<_> = there
        .map(|f| f.path())
        .filter(|p| {
            let name = p.file_name().map(|n| n.to_string_lossy()).unwrap_or_default();
            p != path && name.starts_with(&stem) && name.ends_with(".wireskein")
        })
        // (one that holds no alignment is not read: it may be long)
        .filter(|p| wireskein_io::markers::entries(p, wireskein_io::markers::ALIGNMENT).is_ok_and(|e| !e.is_empty()))
        .collect();
    files.sort_by_key(|p| in_order(&p.file_stem().unwrap_or_default().to_string_lossy()));
    files.truncate(MOST);
    files
}

/// A name's place: several of a kind as they were numbered (`run.demo`, `run.demo-2`, `run.demo-10`).
#[cfg(feature = "native")]
fn in_order(stem: &str) -> (String, u32) {
    let numbered = stem
        .rsplit_once('-')
        .and_then(|(kind, n)| Some((kind, n.parse().ok()?)));
    let (kind, n) = numbered.unwrap_or((stem, 1));
    (kind.into(), n)
}

impl Session {
    /// Another recording shown under the open one: 0 the compared one, from 1 those captured with it.
    pub fn other(&self, of: usize) -> Option<&Reference> {
        match of {
            0 => self.reference.as_ref(),
            k => self.doc.as_ref()?.beside.get(k - 1),
        }
    }
    /// Every other recording shown under the open one, top to bottom, each with what `other` calls it.
    pub fn others(&self) -> impl Iterator<Item = (usize, &Reference)> {
        let beside = self.doc.as_ref().map(|d| &d.beside[..]).unwrap_or_default();
        let beside = beside.iter().enumerate().map(|(k, r)| (k + 1, r));
        beside.chain(self.reference.as_ref().map(|r| (0, r)))
    }
    /// What each one's lines did between the cursors, in its own ticks (`reference_measure`).
    pub fn other_measures(&self) -> Vec<(usize, crate::measure::PairMeasure)> {
        let [Some(a), Some(b)] = self.cursors else {
            return vec![];
        };
        let one = |(of, r): (usize, &Reference)| {
            let (ra, rb) = crate::compare::ref_span(r, a, b);
            (of, crate::measure::pair(&r.doc, ra, rb))
        };
        self.others().map(one).collect()
    }

    /// Those captured with the recording just opened, as its file's neighbours tell.
    pub(crate) fn find_beside(&mut self) {
        #[cfg(feature = "native")]
        {
            let Some(d) = self.doc.as_ref().filter(|_| self.with_beside) else {
                return;
            };
            let crate::document::Source::Path(p) = &d.source else {
                return;
            };
            if d.part != 0 || d.capture_id.is_none() {
                return;
            }
            let found = written_with(p)
                .into_iter()
                .filter_map(|p| Document::open_path(&p, 0).ok());
            let theirs: Vec<Document> = found
                .filter(|r| crate::compare::alignment(d, r, &AlignBy::File).is_ok())
                .collect();
            for r in theirs {
                let _ = self.put_beside(r);
            }
        }
    }

    /// One given by hand (`Command::OpenBeside`): only where a file holds the alignment of the two; one there already
    /// stays as it is.
    pub(crate) fn open_beside(&mut self, doc: Document) -> Result<(), String> {
        let main = self.doc()?;
        let there = |r: &Reference| r.doc.title == doc.title && r.doc.capture_id == doc.capture_id;
        if main.beside.iter().any(there) {
            return Ok(());
        }
        if crate::compare::alignment(main, &doc, &AlignBy::File).is_err() {
            return Err(crate::text::tr("beside.not_with", self.lang).replace("{name}", &doc.title));
        }
        self.put_beside(doc)
    }

    /// A recording captured with the open one put under it, its summaries and its analysis queued.
    pub(crate) fn put_beside(&mut self, doc: Document) -> Result<(), String> {
        let mut r = Reference::captured_with(doc);
        r.align(self.doc()?, &AlignBy::Auto)?;
        let jobs = jobs_of(&r.doc);
        self.doc_mut()?.beside.push(r);
        for j in jobs {
            self.queue(j);
        }
        Ok(())
    }

    /// Those of the recording that was open taken over by the one in its place, cut from it or whole again.
    pub(crate) fn bring_beside(&mut self, from: &mut Document) {
        let Some(d) = self.doc.as_mut() else { return };
        let on = (d.cut_at - from.cut_at) as f64;
        let mut all = std::mem::take(&mut from.beside);
        let mut jobs = vec![];
        for r in &mut all {
            r.offset -= on;
            jobs.extend(jobs_of(&r.doc));
        }
        d.beside = all;
        for j in jobs {
            self.queue(j);
        }
    }

    /// One of them, by what `other` calls it.
    fn beside_mut(&mut self, of: usize) -> Result<&mut Reference, String> {
        let lang = self.lang;
        let all = self.doc.as_mut().map(|d| &mut d.beside);
        all.and_then(|b| b.get_mut(of.checked_sub(1)?))
            .ok_or_else(|| crate::text::tr("beside.none", lang).to_string())
    }

    /// Moved by hand, so much later than it is now (`Command::ShiftBeside`).
    pub(crate) fn shift_beside(&mut self, of: usize, seconds: f64) -> Result<(), String> {
        let hz = self.doc()?.tick_hz;
        let r = self.beside_mut(of)?;
        let offset = r.offset + seconds * hz;
        if !offset.is_finite() {
            return Err("an offset in seconds".into());
        }
        r.offset = offset;
        r.by = AlignBy::Offset { seconds: offset / hz };
        r.asked = r.by.clone();
        self.tiles.clear();
        Ok(())
    }

    /// A bus of one's shown on the waveform or not (`Command::HideBesideClaim`).
    pub(crate) fn hide_beside_claim(&mut self, of: usize, claim: usize, hidden: bool) -> Result<(), String> {
        let r = self.beside_mut(of)?;
        let a = r.doc.analysis.as_ref().ok_or("no such bus")?;
        r.layout.hide_bus(&a.claims, claim, hidden).ok_or("no such bus")?;
        Ok(())
    }

    /// One no longer shown (`Command::CloseBeside`): its file stays.
    pub(crate) fn close_beside(&mut self, of: usize) -> Result<(), String> {
        let g = self.beside_mut(of)?.doc.generation;
        self.doc_mut()?.beside.remove(of - 1);
        self.cancel_where(|_, x| x == g);
        (self.hover, self.hover_ref) = (None, None);
        self.tiles.clear();
        Ok(())
    }

    /// Where those moved by hand are, kept in their files (saved with the recording). One held as its file's bytes
    /// (the web) is a file to keep like the recording's own, each handed over by `take_delivery`.
    pub(crate) fn save_beside(&mut self) -> Result<(), String> {
        let Some(d) = self.doc.as_mut().filter(|d| d.beside_moved()) else {
            return Ok(());
        };
        let (title, hz) = (d.title.clone(), d.tick_hz);
        let id = d.capture_id.clone().unwrap_or_default();
        for r in d.beside.iter_mut().filter(|r| moved(r)) {
            let entry = r.entry(hz);
            let given = r.doc.save_alignment(&title, &id, &entry)?;
            (r.by, r.asked) = (AlignBy::File, AlignBy::File);
            if let Some((name, bytes)) = given {
                self.deliveries.push_back(Delivery::Outcome(Outcome::File {
                    name,
                    mime: "application/zip",
                    bytes,
                    origin: r.doc.origin.clone(),
                    overwrite: false,
                }));
            }
        }
        Ok(())
    }
}
