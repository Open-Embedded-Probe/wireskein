//! What `capture` says of a capture it wrote (`said`): the lines both command lines print, so they say the same.

use crate::{Acquired, Request};
use serde_json::Value;
use std::path::Path;

const LOSS_LINES: usize = 3;
const BUFFER_WARN_MS: f64 = 5.0;

/// The lines `capture` prints (true: on stderr), in order, and whether the capture failed (data lost).
#[derive(Debug, Clone, Default)]
pub struct Said {
    pub lines: Vec<(bool, String)>,
    pub failed: bool,
}

/// What `capture` says of a capture written to `out` (wsk: as a WireSkein file): what was taken, how the link went,
/// the soft trigger's windows, the losses (Python's `capture_cmd` lines), each line for stdout or stderr in order;
/// `failed` when data was lost (exit 1). `wireskein-rs capture` and Python's `wireskein capture` (through the
/// wheel's core) print these.
pub fn said(out: &Path, req: &Request, got: &Acquired, wsk: bool) -> Said {
    let mut said_lines: Vec<(bool, String)> = vec![];
    macro_rules! println {
        ($($t:tt)*) => { said_lines.push((false, format!($($t)*))) };
    }
    macro_rules! eprintln {
        ($($t:tt)*) => { said_lines.push((true, format!($($t)*))) };
    }
    let shown = out.display();
    let rate = got.tick_hz.0 as f64 / got.tick_hz.1 as f64;
    let parts = got.all_parts();
    let (what, n_parts, total) = if wsk && let Ok(raw) = wireskein_io::markers::read_header(out) {
        let ps = raw.get("parts").list();
        let chans = ps
            .first()
            .map(|p| p.get("channels").list().to_vec())
            .unwrap_or_default();
        let coarse = chans.iter().filter(|c| c.get("encoding").s() == Some("events")).count();
        let n_analog = chans
            .iter()
            .filter(|c| c.get("encoding").s().is_some_and(|e| e.starts_with("analog")))
            .count();
        let what = format!(
            "{} logic{}{} channels",
            chans.len() - n_analog,
            if coarse > 0 {
                format!(" ({coarse} as changes at a coarser step)")
            } else {
                String::new()
            },
            if n_analog > 0 {
                format!(" + {n_analog} analog")
            } else {
                String::new()
            }
        );
        let total: i64 = ps.iter().map(|p| p.get("ticks").i().unwrap_or(0)).sum();
        (what, ps.len(), total)
    } else {
        let n = parts.first().map(|p| p.channels.len()).unwrap_or(0);
        let total = parts.iter().map(|p| p.samples.unwrap_or(0) as i64).sum();
        (format!("{n} logic channels"), parts.len(), total)
    };
    let g = |x: f64| crate::fmt_g(x);
    if n_parts > 1 {
        println!(
            "{shown}: {what}, {n_parts} parts, {total} ticks taken at {} Hz ({} s)",
            g(rate),
            g(total as f64 / rate)
        );
    } else {
        println!(
            "{shown}: {what}, {total} ticks at {} Hz ({} s)",
            g(rate),
            g(total as f64 / rate)
        );
        if let Some(p) = parts.first() {
            for c in &p.channels {
                if let crate::Chan::Analog(x) = c {
                    if let Some(want) = req.analog_samples.filter(|&w| x.n < w) {
                        println!(
                            "note: {}: {} samples of the {want} asked (the probe's limit)",
                            x.name, x.n
                        );
                    }
                    continue;
                }
                let end = c.end();
                if c.step() == 1 && req.samples > 0 && end < req.samples {
                    println!(
                        "note: {}: {end} samples of the {} asked (the probe's limit)",
                        c.name(),
                        req.samples
                    );
                } else if c.step() > 1 && req.samples > 0 && end < req.samples {
                    println!(
                        "note: {}: covers {end} of the {} samples asked (the probe's limit)",
                        c.name(),
                        req.samples
                    );
                }
            }
        }
    }
    let probe = got.meta.get("probe").cloned().unwrap_or(Value::Null);
    if let Some(link) = probe.get("link") {
        let mut items = vec![];
        if link.get("rate").and_then(|v| v.as_f64()) == Some(0.0) {
            items.push(format!(
                "not raised ({})",
                link.get("why").and_then(|v| v.as_str()).unwrap_or("no serial port")
            ));
        }
        let jl = |k: &str| link.get(k).and_then(|v| v.as_f64()).unwrap_or(0.0);
        items.push(format!("opened in {:.2} s", jl("open_s")));
        let kb = jl("read_bytes") / 1000.0;
        let r = if jl("read_s") > 0.0 {
            format!(" ({:.1} KB/s)", kb / jl("read_s"))
        } else {
            String::new()
        };
        items.push(format!("read {kb:.1} KB in {:.2} s{r}", jl("read_s")));
        println!("link: {}", items.join(", "));
    }
    if let Some(d) = probe.get("data") {
        let dj = |k: &str| d.get(k).and_then(|v| v.as_f64()).unwrap_or(0.0);
        println!(
            "data: format {}, {:.1} KB (expected {:.1} KB, format 0 {:.1} KB), blocks of {} samples",
            d.get("format").unwrap_or(&Value::Null),
            dj("bytes") / 1000.0,
            dj("expected_bytes") / 1000.0,
            dj("format0_bytes") / 1000.0,
            d.get("block").unwrap_or(&Value::Null)
        );
    }
    if let Some(r) = probe.get("data_rate").and_then(|v| v.as_f64()) {
        println!("data rate: {} MB/s", wireskein_io::pyfmt::g(r / 1e6, 3));
    }
    if (rate - req.rate_hz as f64).abs() > 1e-6 * req.rate_hz as f64 {
        println!(
            "note: the probe took {} Hz (asked {}): the nearest it keeps",
            g(rate),
            g(req.rate_hz as f64)
        );
    }
    if let Some(ms) = probe
        .get("stream_buffer")
        .and_then(|b| b.get("tolerable_delay_s"))
        .and_then(|v| v.as_f64())
        .map(|s| s * 1e3)
    {
        let bytes = probe["stream_buffer"]["bytes"].clone();
        println!(
            "buffer: {bytes} B on the probe: this host may pause {} ms before it drops{}",
            wireskein_io::pyfmt::g(ms, 3),
            if ms < BUFFER_WARN_MS {
                " (short: a busy host will lose data; a lower --rate or fewer channels gives more)"
            } else {
                ""
            }
        );
    }
    if let Some(st) = got.meta.get("stream") {
        let kb = st["bytes"].as_f64().unwrap_or(0.0) / 1000.0;
        let rs = st["read_s"].as_f64().unwrap_or(0.0);
        println!(
            "stream: {kb:.1} KB in {} frames over {rs:.2} s{}",
            st["frames"],
            if rs > 0.0 {
                format!(" ({:.1} KB/s)", kb / rs)
            } else {
                String::new()
            }
        );
    }
    if let Some(st) = got.meta.get("soft_trigger") {
        let n = |k: &str| st[k].as_u64().unwrap_or(0);
        println!(
            "soft trigger: {}: {} window{} kept{}, {} samples evaluated ({} matches)",
            st["spec"].as_str().unwrap_or(""),
            n("kept"),
            if n("kept") != 1 { "s" } else { "" },
            if n("short") > 0 {
                format!(" ({} cut short)", n("short"))
            } else {
                String::new()
            },
            n("evaluated_samples"),
            n("found"),
        );
        if n("skipped_samples") > 0 || n("missed") > 0 {
            eprintln!(
                "note: the trigger's evaluator was slower than the stream: it skipped {} samples ({} triggers found                  too late); the data is whole, the search was not",
                n("skipped_samples"),
                n("missed")
            );
        }
    }
    if let Some(odd) = got
        .meta
        .get("repeat")
        .and_then(|r| r.get("without_trigger"))
        .and_then(|v| v.as_array())
    {
        let first: Vec<String> = odd.iter().take(8).map(|v| v.to_string()).collect();
        eprintln!(
            "note: {} of the {} acquisitions came without a trigger (parts {}{}): the probe took them straight after \
             the one before",
            odd.len(),
            n_parts,
            first.join(", "),
            if odd.len() > 8 { ", ..." } else { "" }
        );
    }
    if !got.lost.is_empty() {
        let lost = &got.lost;
        let ticks: i64 = lost.iter().filter_map(|x| x.ticks).sum();
        let mut lines = vec![format!(
            "INCOMPLETE: {} loss{}",
            lost.len(),
            if lost.len() != 1 { "es" } else { "" }
        )];
        if ticks > 0 {
            lines[0] += &format!(
                ", {ticks} ticks lost against {total} taken ({} %)",
                wireskein_io::pyfmt::g(ticks as f64 / (ticks + total) as f64 * 100.0, 2)
            );
        }
        let mut shown_: Vec<&crate::Loss> = lost.iter().take(LOSS_LINES).collect();
        if lost.len() > LOSS_LINES {
            shown_.push(lost.last().expect("a loss"));
        }
        for x in shown_ {
            lines.push(format!(
                "  after part {}: {}{}{}",
                x.after_part,
                x.reason,
                x.ticks
                    .filter(|&t| t != 0)
                    .map(|t| format!(" ({t} ticks)"))
                    .unwrap_or_default(),
                if x.stopped { ", stopped there" } else { "" }
            ));
        }
        if lost.len() > LOSS_LINES + 1 {
            lines.insert(1 + LOSS_LINES, format!("  ... {} more", lost.len() - LOSS_LINES - 1));
        }
        for l in lines {
            eprintln!("{l}");
        }
        eprintln!("{shown}: kept what was taken; the capture failed");
        return Said {
            lines: said_lines,
            failed: true,
        };
    }
    Said {
        lines: said_lines,
        failed: false,
    }
}
