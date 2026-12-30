//! Several devices taken at the same time, each into a recording of its own (`capture ... --and ...`): all opened
//! first, then started together, and each of the others laid onto the first's time by this computer's clock
//! (`wireskein_io::alignment`), which a signal both have, or a hand, puts right after.

use crate::driver::{self, Ctl, Open};
use crate::error::{Error, Result};
use crate::parts::Acquired;
use crate::request::{Keep, Mode, Request};
use crate::source::{Registry, split};
use serde_json::{Map, json};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::time::Duration;

/// One of the captures.
#[derive(Debug, Clone)]
pub struct Job {
    pub source: String,
    pub req: Request,
    pub out: PathBuf,
    /// a note kept in its recording
    pub note: Option<String>,
}

/// How one of them went: its lines as a command says them (on stderr or not), and whether it failed (data lost, or no
/// recording at all).
#[derive(Debug, Clone, PartialEq)]
pub struct Told {
    pub lines: Vec<(bool, String)>,
    pub failed: bool,
}

/// Whether a capture ends by itself: one that does not (a stream of no length) runs until the others are done.
fn ends(req: &Request) -> bool {
    req.mode != Mode::Stream || req.duration().is_some() || req.soft_trigger.as_ref().is_some_and(|t| t.count.is_some())
}

impl Registry {
    /// Every capture of `jobs` at once: opened one after the other (one that does not open: none is started), started
    /// together. `stop` ends them all.
    pub fn capture_all(&self, jobs: &[Job], how: &Open, stop: &AtomicBool) -> Result<Vec<Result<Acquired>>> {
        if jobs.len() > 1 && !jobs.iter().any(|j| ends(&j.req)) {
            return Err(Error::Value(
                "none of them ends by itself: give one of them a length (--samples, or --duration)".into(),
            ));
        }
        let mut open = vec![];
        for j in jobs {
            let named = |e: Error| e.of(&j.source);
            j.req.check().map_err(named)?;
            let (k, a) = split(&j.source)?;
            open.push(self.driver(k)?.open(a, how).map_err(named)?);
        }
        let ctls: Vec<Ctl> = jobs.iter().map(|_| Ctl::new()).collect();
        let left = AtomicUsize::new(jobs.iter().filter(|j| ends(&j.req)).count());
        let running = AtomicUsize::new(jobs.len());
        let gate = std::sync::Barrier::new(jobs.len());
        Ok(std::thread::scope(|s| {
            let (left, running, gate) = (&left, &running, &gate);
            let each: Vec<_> = (open.into_iter().zip(jobs).zip(&ctls))
                .map(|((dev, j), ctl)| {
                    s.spawn(move || {
                        gate.wait();
                        let got = driver::capture_open(dev, &j.req, ctl);
                        if ends(&j.req) {
                            left.fetch_sub(1, Ordering::SeqCst);
                        }
                        running.fetch_sub(1, Ordering::SeqCst);
                        got
                    })
                })
                .collect();
            while running.load(Ordering::SeqCst) > 0 {
                let all = stop.load(Ordering::SeqCst);
                for (j, c) in jobs.iter().zip(&ctls) {
                    if all || !ends(&j.req) && left.load(Ordering::SeqCst) == 0 {
                        c.stop();
                    }
                }
                std::thread::sleep(Duration::from_millis(10));
            }
            let failed = || Err(Error::Runtime("its capture failed".into()));
            each.into_iter()
                .map(|h| h.join().unwrap_or_else(|_| failed()))
                .collect()
        }))
    }

    /// The same, each written to its file, and laid onto the first by the clock: how each went.
    pub fn capture_files(&self, jobs: &[Job], how: &Open, stop: &AtomicBool) -> Result<Vec<Told>> {
        let mut jobs = jobs.to_vec();
        for j in jobs.iter_mut() {
            if j.req.keep == Keep::Losses {
                return Err(Error::Value("--keep losses: of one device at a time".into()));
            }
            if !wireskein_io::write::writes_wireskein(&j.out) {
                return Err(Error::Value(format!(
                    "{}: devices taken together are written as .wireskein (their alignment is kept in them)",
                    j.out.display()
                )));
            }
            if j.req.mode == Mode::Stream {
                let full = std::path::absolute(&j.out)?;
                j.req.spool_dir = full.parent().map(PathBuf::from);
            }
        }
        for (k, j) in jobs.iter().enumerate() {
            if jobs[..k].iter().any(|o| o.out == j.out) {
                return Err(Error::Value(format!("{}: the output of two of them", j.out.display())));
            }
        }
        let got = self.capture_all(&jobs, how, stop)?;
        let mut told: Vec<Told> = (jobs.iter().zip(got)).map(|(j, got)| written(j, got)).collect();
        let there = |t: &Told| t.lines.iter().any(|(err, _)| !err);
        for k in 1..jobs.len() {
            if !there(&told[0]) || !there(&told[k]) {
                continue;
            }
            let (path, to) = (&jobs[k].out, &jobs[0].out);
            let line = wireskein_io::alignment::by_clock(path, to).and_then(|e| {
                wireskein_io::alignment::save_between(path, to, &e)?;
                Ok(wireskein_io::alignment::said(path, to, &e))
            });
            told[k].lines.push(match line {
                Ok(l) => (false, l),
                Err(e) => (true, format!("note: not laid onto {}: {e}", to.display())),
            });
        }
        Ok(told)
    }
}

/// A capture written to its file: how it went.
fn written(j: &Job, got: Result<Acquired>) -> Told {
    let failed = |e: String| Told {
        lines: vec![(true, format!("{}: {e}", j.source))],
        failed: true,
    };
    let got = match got {
        Ok(g) => g,
        Err(e) => return failed(e.to_string()),
    };
    let mut extra = Map::new();
    extra.insert("source".into(), json!(j.source));
    extra.insert("requested_rate".into(), json!(j.req.rate_hz));
    let w = crate::write_spending(&got, &j.out, &extra, &[]);
    if let Some(d) = &got.temp_dir {
        let _ = std::fs::remove_dir_all(d);
    }
    if let Err(e) = w {
        return failed(e.to_string());
    }
    let s = crate::said::said(&j.out, &j.req, &got, true);
    let mut lines: Vec<(bool, String)> = s.lines.into_iter().collect();
    if let Some(n) = &j.note
        && let Err(e) = wireskein_io::attach::note(&j.out, &wireskein_io::j::J::from(n.as_str()), &[])
    {
        lines.push((true, format!("note: {e}")));
    }
    Told {
        lines,
        failed: s.failed,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::demo::Demo;

    fn job(source: &str, dir: &std::path::Path, name: &str, f: impl FnOnce(&mut Request)) -> Job {
        let mut req = Request::new(vec![("A".into(), "D3".into())], 100_000, 10_000);
        f(&mut req);
        Job {
            source: source.into(),
            req,
            out: dir.join(name),
            note: None,
        }
    }

    #[test]
    fn two_devices_at_once_on_one_time() {
        let dir = std::env::temp_dir().join(format!("wsk-together-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let reg = Registry::new().with(Box::new(Demo));
        // a memory device of a tenth of a second, and a stream that runs until it is done
        let real = "demo:counter?lines=8&pace=real";
        let jobs = [
            job(&format!("{real}&type=memory"), &dir, "a.wireskein", |_| ()),
            job(real, &dir, "b.wireskein", |r| {
                r.mode = Mode::Stream;
                r.duration_s = Some(crate::soft::UNTIL_STOPPED_S);
            }),
        ];
        let told = reg
            .capture_files(&jobs, &Open::new("test"), &AtomicBool::new(false))
            .unwrap();
        assert!(told.iter().all(|t| !t.failed), "{told:?}");
        let last = &told[1].lines.last().unwrap().1;
        assert!(last.contains("onto a.wireskein") && last.contains("clock"), "{last}");
        let e = wireskein_io::alignment::between(&jobs[1].out, &jobs[0].out)
            .unwrap()
            .unwrap();
        // started together, on a computer that may be busy
        let us = e.get("offset_us").f().unwrap().abs();
        assert!(us < 500_000.0, "{us}");
        let b = wireskein_io::read(&jobs[1].out).unwrap();
        assert!(
            b.parts[0].ticks >= 5_000,
            "it ran while the other did: {}",
            b.parts[0].ticks
        );

        // one that does not open: none is taken; two of no length: refused
        let mut bad = jobs.to_vec();
        bad[1].source = "demo:nothing".into();
        assert!(
            reg.capture_files(&bad, &Open::new("test"), &AtomicBool::new(false))
                .is_err()
        );
        let endless = [
            jobs[1].clone(),
            job(real, &dir, "c.wireskein", |r| *r = jobs[1].req.clone()),
        ];
        assert!(
            reg.capture_files(&endless, &Open::new("test"), &AtomicBool::new(false))
                .is_err()
        );
        let _ = std::fs::remove_dir_all(&dir);
    }
}
