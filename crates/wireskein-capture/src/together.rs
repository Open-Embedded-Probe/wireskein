//! Several devices taken at the same time, each into a recording of its own (`capture ... --and ...`): all opened
//! first, then started together, and each of the others laid onto the first's time by this computer's clock
//! (`wireskein_io::alignment`), which a signal both have, or a hand, puts right after.

use crate::driver::{self, Ctl, Open};
use crate::error::{Error, Result};
use crate::parts::Acquired;
use crate::request::{Keep, Mode, Request};
use crate::source::{Registry, split};
use serde_json::{Map, json};
use std::path::{Path, PathBuf};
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
    /// more entries of its recording (a form's: `wireskein-view`'s `plan::entry_files`)
    pub extras: Vec<(String, Vec<u8>)>,
}

/// How one of them went: its lines as a command says them (on stderr or not), and whether it failed (data lost, or no
/// recording at all).
#[derive(Debug, Clone, PartialEq)]
pub struct Told {
    pub lines: Vec<(bool, String)>,
    pub failed: bool,
    /// its recording is there (whole, or as far as it came)
    pub written: bool,
}

/// The file of one of several devices that was given none: the first's name with this one's kind (`run.wireskein`:
/// `run.ppk2.wireskein`), none of `taken`.
pub fn beside(first: &Path, source: &str, taken: &[PathBuf]) -> PathBuf {
    let stem = first.file_stem().unwrap_or_default().to_string_lossy();
    let kind = source.split(':').next().unwrap_or_default();
    let named = |n: usize| match n {
        1 => first.with_file_name(format!("{stem}.{kind}.wireskein")),
        n => first.with_file_name(format!("{stem}.{kind}-{n}.wireskein")),
    };
    (1..).map(named).find(|p| !taken.contains(p)).unwrap_or_default()
}

/// The recording `path` laid onto `to` by this computer's clock, kept in it: how, as a command says it.
pub fn onto(path: &Path, to: &Path) -> std::result::Result<String, String> {
    let e = wireskein_io::alignment::by_clock(path, to).and_then(|e| {
        wireskein_io::alignment::save_between(path, to, &e)?;
        Ok(wireskein_io::alignment::said(path, to, &e))
    });
    e.map_err(|e| format!("not laid onto {}: {e}", to.display()))
}

/// A stream's pieces put beside its file.
fn spooled_there(j: &mut Job) -> Result<()> {
    if j.req.mode == Mode::Stream {
        let full = std::path::absolute(&j.out)?;
        j.req.spool_dir = full.parent().map(PathBuf::from);
    }
    Ok(())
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
        let ctls: Vec<Ctl> = jobs.iter().map(|_| Ctl::new()).collect();
        self.capture_each(jobs, &ctls, how, stop, false)
    }

    /// The same, each held by its own of `ctls`. One that does not end by itself runs until those that do are done;
    /// with `leads` the first is waited for as they are, whether it ends by itself or not (an app's form, the others
    /// beside it).
    fn capture_each(
        &self,
        jobs: &[Job],
        ctls: &[Ctl],
        how: &Open,
        stop: &AtomicBool,
        leads: bool,
    ) -> Result<Vec<Result<Acquired>>> {
        let awaited: Vec<bool> = (jobs.iter().enumerate())
            .map(|(k, j)| ends(&j.req) || leads && k == 0)
            .collect();
        let mut open = vec![];
        for j in jobs {
            let named = |e: Error| e.of(&j.source);
            j.req.check().map_err(named)?;
            let (k, a) = split(&j.source)?;
            open.push(self.driver(k)?.open(a, how).map_err(named)?);
        }
        let left = AtomicUsize::new(awaited.iter().filter(|a| **a).count());
        let running = AtomicUsize::new(jobs.len());
        let gate = std::sync::Barrier::new(jobs.len());
        Ok(std::thread::scope(|s| {
            let (left, running, gate) = (&left, &running, &gate);
            let each: Vec<_> = (open.into_iter().zip(jobs).zip(ctls).zip(&awaited))
                .map(|(((dev, j), ctl), awaited)| {
                    s.spawn(move || {
                        gate.wait();
                        let got = driver::capture_open(dev, &j.req, ctl);
                        if *awaited {
                            left.fetch_sub(1, Ordering::SeqCst);
                        }
                        running.fetch_sub(1, Ordering::SeqCst);
                        got
                    })
                })
                .collect();
            while running.load(Ordering::SeqCst) > 0 {
                let all = stop.load(Ordering::SeqCst);
                for (awaited, c) in awaited.iter().zip(ctls) {
                    if all || !awaited && left.load(Ordering::SeqCst) == 0 {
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
            spooled_there(j)?;
        }
        for (k, j) in jobs.iter().enumerate() {
            if jobs[..k].iter().any(|o| o.out == j.out) {
                return Err(Error::Value(format!("{}: the output of two of them", j.out.display())));
            }
        }
        let got = self.capture_all(&jobs, how, stop)?;
        let mut told: Vec<Told> = (jobs.iter().zip(got)).map(|(j, got)| written(j, got)).collect();
        for k in 1..jobs.len() {
            if !told[0].written || !told[k].written {
                continue;
            }
            told[k].lines.push(match onto(&jobs[k].out, &jobs[0].out) {
                Ok(l) => (false, l),
                Err(e) => (true, format!("note: {e}")),
            });
        }
        Ok(told)
    }

    /// A capture held by `ctl` with `others` beside it, each of them written to its file: the first's samples given
    /// back (its caller writes it, and lays the others onto it: `onto`), and how the others went. The others end with
    /// it, or by themselves.
    pub fn capture_beside(
        &self,
        first: Job,
        ctl: &Ctl,
        mut others: Vec<Job>,
        how: &Open,
    ) -> Result<(Result<Acquired>, Vec<Told>)> {
        for j in &mut others {
            spooled_there(j)?;
        }
        let mut ctls = vec![ctl.clone()];
        ctls.extend(others.iter().map(|_| Ctl::new()));
        others.insert(0, first);
        let mut got = self
            .capture_each(&others, &ctls, how, &ctl.stop_flag(), true)?
            .into_iter();
        let main = got.next().unwrap_or(Err(Error::Runtime("nothing taken".into())));
        Ok((
            main,
            others[1..].iter().zip(got).map(|(j, got)| written(j, got)).collect(),
        ))
    }
}

/// A capture written to its file: how it went.
fn written(j: &Job, got: Result<Acquired>) -> Told {
    let failed = |e: String| Told {
        lines: vec![(true, format!("{}: {e}", j.source))],
        failed: true,
        written: false,
    };
    let got = match got {
        Ok(g) => g,
        Err(e) => return failed(e.to_string()),
    };
    let mut extra = Map::new();
    extra.insert("source".into(), json!(j.source));
    extra.insert("requested_rate".into(), json!(j.req.rate_hz));
    let w = crate::write_spending(&got, &j.out, &extra, &j.extras);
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
        written: true,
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
            extras: vec![],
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

        // one that leads: waited for though it does not end by itself, and one beside it that does not ends with it
        let ctl = Ctl::new();
        let c = ctl.clone();
        let stopper = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(400));
            c.stop();
        });
        let names = [
            beside(&jobs[0].out, real, &[]),
            beside(&jobs[0].out, real, &[dir.join("a.demo.wireskein")]),
        ];
        assert_eq!(names, [dir.join("a.demo.wireskein"), dir.join("a.demo-2.wireskein")]);
        let mut others = vec![jobs[0].clone(), jobs[1].clone()];
        for (j, n) in others.iter_mut().zip(&names) {
            j.out = n.clone();
        }
        let (main, told) = reg
            .capture_beside(jobs[1].clone(), &ctl, others, &Open::new("test"))
            .unwrap();
        stopper.join().unwrap();
        let led = dir.join("led.wireskein");
        crate::write_spending(&main.unwrap(), &led, &Map::new(), &[]).unwrap();
        let ticks = wireskein_io::read(&led).unwrap().parts[0].ticks;
        assert!(ticks > 15_000, "longer than the one beside it that ended: {ticks}");
        assert!(told.iter().all(|t| t.written && !t.failed), "{told:?}");
        assert!(names.iter().all(|n| n.exists()));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
