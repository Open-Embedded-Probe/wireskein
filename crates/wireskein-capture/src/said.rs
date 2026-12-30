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

/// How many of the samples asked for before the trigger are not there, as it came before they were taken.
fn early_by(req: &Request, p: &crate::Part) -> u64 {
    let at = p.meta.get("trigger_tick").and_then(|v| v.as_u64());
    match (&req.trigger, req.pretrigger, at) {
        (Some(_), Some(want), Some(at)) => want.saturating_sub(at),
        _ => 0,
    }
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
    // a tally (`Keep::Losses`): no samples, what came and what was lost
    let tally = got.meta.get("tally");
    let (what, n_parts, total) = if let Some(t) = tally {
        let n = t["channels"].as_array().map(|a| a.len()).unwrap_or(0);
        (
            crate::channels_said(n, 0),
            t["stretches"].as_u64().unwrap_or(0) as usize,
            t["ticks"].as_i64().unwrap_or(0),
        )
    } else if wsk && let Ok(raw) = wireskein_io::markers::read_header(out) {
        let ps = raw.get("parts").list();
        let chans = ps
            .first()
            .map(|p| p.get("channels").list().to_vec())
            .unwrap_or_default();
        let n_analog = chans
            .iter()
            .filter(|c| c.get("encoding").s().is_some_and(|e| e.starts_with("analog")))
            .count();
        let what = crate::channels_said(chans.len() - n_analog, n_analog);
        let total: i64 = ps.iter().map(|p| p.get("ticks").i().unwrap_or(0)).sum();
        (what, ps.len(), total)
    } else {
        let n = parts.first().map(|p| p.channels.len()).unwrap_or(0);
        let total = parts.iter().map(|p| p.samples.unwrap_or(0) as i64).sum();
        (crate::channels_said(n, 0), parts.len(), total)
    };
    let g = |x: f64| crate::fmt_g(x);
    if tally.is_some() {
        println!(
            "{shown}: a tally of {what}, {total} ticks received at {} ({} s), in {n_parts} stretch{}; no samples kept",
            crate::fmt_rate(rate),
            g(total as f64 / rate),
            if n_parts != 1 { "es" } else { "" }
        );
    } else if n_parts > 1 {
        println!(
            "{shown}: {what}, {n_parts} parts, {total} ticks taken at {} ({} s)",
            crate::fmt_rate(rate),
            g(total as f64 / rate)
        );
    } else {
        println!(
            "{shown}: {what}, {total} ticks at {} ({} s)",
            crate::fmt_rate(rate),
            g(total as f64 / rate)
        );
        if let Some(p) = parts.first() {
            let early = early_by(req, p);
            if early > 0 {
                println!(
                    "note: the trigger came early: {} samples before it of the {} asked",
                    req.pretrigger.unwrap_or(0) - early,
                    req.pretrigger.unwrap_or(0)
                );
            }
            for c in &p.channels {
                if let crate::Chan::Analog(x) = c {
                    let less = |w: u64| (early as u128 * w as u128).div_ceil(req.samples.max(1) as u128) as u64;
                    if let Some(want) = req.analog_samples.filter(|&w| x.n + less(w) < w) {
                        println!(
                            "note: {}: {} samples of the {want} asked (the probe's limit)",
                            x.name, x.n
                        );
                    }
                    continue;
                }
                let end = c.end();
                let short = req.samples > 0 && end + early < req.samples;
                if c.step() == 1 && short {
                    println!(
                        "note: {}: {end} samples of the {} asked (the probe's limit)",
                        c.name(),
                        req.samples
                    );
                } else if c.step() > 1 && short {
                    println!(
                        "note: {}: covers {end} of the {} samples asked (the probe's limit)",
                        c.name(),
                        req.samples
                    );
                }
            }
        }
    }
    // one until stopped that ended by itself (of a set length it is among the losses)
    if got.lost.is_empty()
        && let Some(what) = match got.meta.get("ended_by").and_then(|v| v.as_str()) {
            Some("disk") => Some("the disk filled up"),
            Some("memory") => Some("the memory ran out"),
            _ => None,
        }
    {
        eprintln!("note: ended by itself before {what}; what was taken is kept");
    }
    // what a driver says of what it took (an input past its range)
    for x in got
        .meta
        .get("capture_notes")
        .and_then(|v| v.as_array())
        .into_iter()
        .flatten()
    {
        eprintln!("note: {}", plain(x));
    }
    let probe = got.meta.get("probe").cloned().unwrap_or(Value::Null);
    if let Some(link) = probe.get("link") {
        println!("link: {}", link_line(link));
    }
    if let Some(d) = probe.get("data") {
        // format 1: what the probe sent against what the setting makes of it, and format 0
        let dj = |k: &str| d.get(k).and_then(|v| v.as_f64()).unwrap_or(0.0);
        let want = ["expected_bytes", "worst_bytes"]
            .iter()
            .find_map(|k| d.get(*k).and_then(|v| v.as_f64()));
        println!(
            "data: format {}, {:.1} KB ({}format 0 {:.1} KB), blocks of {} samples",
            d.get("format").unwrap_or(&Value::Null),
            dj("bytes") / 1000.0,
            want.map(|w| format!("expected {:.1} KB, ", w / 1000.0))
                .unwrap_or_default(),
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
            wireskein_io::pyfmt::g(rate, 10),
            wireskein_io::pyfmt::g(req.rate_hz as f64, 10)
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
        println!("{}", stream_line(st));
    }
    for e in got
        .meta
        .get("end_errors")
        .and_then(|v| v.as_array())
        .into_iter()
        .flatten()
    {
        eprintln!("note: {} (after every byte was taken: the capture is whole)", plain(e));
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
                "note: the trigger's evaluator was slower than the stream: it skipped {} samples ({} triggers found \
                 too late); the data is whole, the search was not",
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
        if tally.is_some() {
            eprintln!("{shown}: the losses tallied; the capture failed");
        } else {
            eprintln!("{shown}: kept what was taken; the capture failed");
        }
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

/// A value as Python's f-string puts it: a string as it is, anything else as JSON.
fn plain(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        v => v.to_string(),
    }
}

/// Python's truth of a JSON value: null, false, 0, "" and empty lists and objects are false.
fn truthy(v: Option<&Value>) -> bool {
    match v {
        None | Some(Value::Null) | Some(Value::Bool(false)) => false,
        Some(Value::Bool(true)) => true,
        Some(Value::Number(n)) => n.as_f64() != Some(0.0),
        Some(Value::String(x)) => !x.is_empty(),
        Some(Value::Array(a)) => !a.is_empty(),
        Some(Value::Object(o)) => !o.is_empty(),
    }
}

/// What a stream moved (meta.stream): its bytes, frames and read time; a stream whose link failed part way has what
/// was taken, without its frames and read time, and why it failed.
pub fn stream_line(st: &Value) -> String {
    let kb = st["bytes"].as_f64().unwrap_or(0.0) / 1000.0;
    let rs = st["read_s"].as_f64();
    format!(
        "stream: {kb:.1} KB{}{}{}{}",
        st.get("frames")
            .filter(|v| !v.is_null())
            .map(|f| format!(" in {f} frames"))
            .unwrap_or_default(),
        rs.map(|r| format!(" over {r:.2} s")).unwrap_or_default(),
        rs.filter(|&r| r > 0.0)
            .map(|r| format!(" ({:.1} KB/s)", kb / r))
            .unwrap_or_default(),
        if truthy(st.get("failed")) {
            format!("; the link failed: {}", plain(&st["failed"]))
        } else {
            String::new()
        }
    )
}

/// How the probe's link went (meta.probe.link): the rate in force and the trials (a serial port's; USB and TCP say
/// why there is none), the open and the read. Python's `cli._link_line`.
pub fn link_line(link: &Value) -> String {
    let mut parts = vec![];
    if link.get("rate").is_some() && !truthy(link.get("rate")) {
        parts.push(format!(
            "not raised ({})",
            link.get("why").map(plain).unwrap_or_else(|| "no serial port".into())
        ));
    } else if let Some(rate) = link.get("rate") {
        let tried: Vec<String> = link
            .get("trials")
            .and_then(|t| t.as_array())
            .map(|a| {
                a.iter()
                    .filter(|t| t["result"].as_str() != Some("committed"))
                    .map(|t| format!("{} {}", plain(&t["rate"]), plain(&t["result"])))
                    .collect()
            })
            .unwrap_or_default();
        let mut x = format!(
            "{} baud{}",
            plain(rate),
            if truthy(link.get("raised")) {
                " (raised)"
            } else {
                " (the boot speed)"
            }
        );
        if !tried.is_empty() {
            x += &format!(", tried {}", tried.join("; "));
        }
        if truthy(link.get("why")) {
            x += &format!(", {}", plain(&link["why"]));
        }
        if truthy(link.get("skipped")) {
            let sk: Vec<String> = link["skipped"]
                .as_array()
                .map(|a| a.iter().map(plain).collect())
                .unwrap_or_default();
            x += &format!(", skipped {} (failed before)", sk.join(", "));
        }
        let downs = link
            .get("step_downs")
            .and_then(|d| d.as_array())
            .cloned()
            .unwrap_or_default();
        for d in &downs {
            x += &format!(
                ", {} -> {} {} ({})",
                plain(&d["from"]),
                if truthy(d.get("to")) {
                    plain(&d["to"])
                } else {
                    "the boot speed".into()
                },
                if truthy(d.get("probation")) {
                    "in its probation"
                } else {
                    "in use"
                },
                plain(&d["why"])
            );
        }
        if truthy(link.get("stepped_down")) && downs.is_empty() {
            x += &format!(", stepped down while in use ({})", plain(&link["stepped_down"]));
        }
        if truthy(link.get("retried")) {
            x += &format!(", retried {} (all failed before)", plain(&link["retried"]));
        }
        if truthy(link.get("remembered")) {
            x += ", rates from what this port and probe did before";
        }
        parts.push(x);
    }
    let jl = |k: &str| link.get(k).and_then(|v| v.as_f64()).unwrap_or(0.0);
    parts.push(format!("opened in {:.2} s", jl("open_s")));
    let kb = jl("read_bytes") / 1000.0;
    let r = if jl("read_s") > 0.0 {
        format!(" ({:.1} KB/s)", kb / jl("read_s"))
    } else {
        String::new()
    };
    parts.push(format!("read {kb:.1} KB in {:.2} s{r}", jl("read_s")));
    parts.join(", ")
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    /// As Python's tests/test_sources.py test_link_line has them.
    #[test]
    fn a_link_line_says_the_rate_its_trials_and_the_read() {
        let line = link_line(
            &json!({"open_s": 4.3, "read_bytes": 64000, "read_s": 6.1, "asked": [1_500_000],
            "rate": 115200, "raised": false, "trials": [{"rate": 1_500_000, "result": "verify broke", "broken_in": 3,
            "broken_out": 0}]}),
        );
        assert_eq!(
            line,
            "115200 baud (the boot speed), tried 1500000 verify broke, opened in 4.30 s, read 64.0 KB in 6.10 s \
             (10.5 KB/s)"
        );
        let line = link_line(
            &json!({"open_s": 0.5, "read_bytes": 64000, "read_s": 0.8, "rate": 500_000,
            "raised": true, "trials": [{"rate": 500_000, "result": "committed"}], "skipped": [1_500_000, 921_600],
            "remembered": true}),
        );
        assert!(
            line.starts_with("500000 baud (raised), skipped 1500000, 921600 (failed before)"),
            "{line}"
        );
        assert!(
            line.contains("rates from what this port and probe did before"),
            "{line}"
        );
        let line = link_line(&json!({"open_s": 0.2, "read_bytes": 0, "read_s": 0.0, "rate": 0, "why": "USB"}));
        assert_eq!(line, "not raised (USB), opened in 0.20 s, read 0.0 KB in 0.00 s");
        let line = link_line(
            &json!({"open_s": 0.2, "read_bytes": 1000, "read_s": 1.0, "rate": 921600,
            "raised": true, "step_downs": [{"from": 1500000, "to": null, "probation": false, "why": "CRC"}]}),
        );
        assert!(line.contains(", 1500000 -> the boot speed in use (CRC)"), "{line}");
    }

    /// Fewer before an early trigger is not the device's limit; fewer after it is.
    #[test]
    fn an_early_trigger_is_said_as_one() {
        let mut q = Request::new(vec![("A".into(), "D0".into())], 1000, 400);
        (q.trigger, q.pretrigger) = (Some(("A".into(), "rise".into())), Some(100));
        let say = |n: u64, tick: u64| {
            let mut a = Acquired {
                tick_hz: (1000, 1),
                channels: vec![crate::Chan::Bits {
                    name: "A".into(),
                    data: crate::Data::Mem(vec![0; 64]),
                    n,
                    step: 1,
                    pin: 0,
                }],
                meta: serde_json::Map::new(),
                parts: None,
                lost: vec![],
                layout: "timeline".into(),
                temp_dir: None,
                samples: Some(n),
            };
            a.meta.insert("trigger_tick".into(), json!(tick));
            let s = said(Path::new("x.sr"), &q, &a, false).lines;
            s.into_iter()
                .filter_map(|l| l.1.strip_prefix("note: ").map(String::from))
                .collect::<Vec<_>>()
        };
        assert_eq!(
            say(330, 30),
            ["the trigger came early: 30 samples before it of the 100 asked"]
        );
        assert_eq!(say(300, 100), ["A: 300 samples of the 400 asked (the probe's limit)"]);
        assert!(say(400, 100).is_empty());
    }

    /// As Python's tests/test_sources.py has a stream whose link failed part way.
    #[test]
    fn a_stream_line_says_what_it_moved_or_why_its_link_failed() {
        let st = json!({"bytes": 8000, "failed": "ShortPayload: TLV 0x24: truncated value"});
        assert_eq!(
            stream_line(&st),
            "stream: 8.0 KB; the link failed: ShortPayload: TLV 0x24: truncated value"
        );
        let st = json!({"bytes": 64000, "frames": 12, "read_s": 2.0});
        assert_eq!(stream_line(&st), "stream: 64.0 KB in 12 frames over 2.00 s (32.0 KB/s)");
    }
}
