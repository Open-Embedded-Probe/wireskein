//! The session's state as JSON for the web's panels: what each panel shows, with times, durations and
//! frequencies already as text under the time base (the frontend formats nothing of the model's).

use serde_json::{Value, json};
use wireskein_view::Session;
use wireskein_view::job::JobState;
use wireskein_view::time::{TimeAxis, TimeBase, fmt_freq};

fn tr(s: &Session, key: &str) -> String {
    wireskein_view::text::tr(key, s.lang).to_string()
}

fn time_base(tb: TimeBase) -> Value {
    serde_json::to_value(tb).unwrap_or(Value::Null)
}

fn doc(s: &Session) -> Value {
    let Some(d) = s.doc.as_ref() else { return Value::Null };
    let axis = s.axis();
    json!({
        "title": d.title,
        "kind": d.kind.map(|k| format!("{k:?}")),
        "synth": d.kind.is_none(),
        "rate": fmt_freq(d.tick_hz),
        "tick_hz": d.tick_hz,
        "n_ticks": d.n_ticks,
        "length": axis.duration(d.n_ticks as f64),
        "lines": d.lines.iter().map(|l| l.name.clone()).collect::<Vec<_>>(),
        "analog": d.analog.iter().map(|a| a.name.clone()).collect::<Vec<_>>(),
        "changes": d.total_edges,
        "parts": d.parts.iter().map(|p| p.number).collect::<Vec<_>>(),
        "part": d.part,
        "failed": d.failed(),
        "losses": d.losses.iter().map(|l| json!({"after_part": l.after_part, "reason": l.reason, "stopped": l.stopped})).collect::<Vec<_>>(),
        "meta": serde_json::to_string_pretty(&d.meta).unwrap_or_default(),
        // withdrawn notes marked, the withdrawals themselves left out (undone notes, `markers::withdrawn`)
        "notes": d.notes.iter().zip(wireskein_view::markers::withdrawn(&d.notes)).filter(|(n, _)| n.withdraws().is_none()).map(|(n, w)| json!({"time": n.time, "text": n.text, "withdrawn": w})).collect::<Vec<_>>(),
        "wall": d.wall_ns().and_then(|w| TimeAxis::wall(1.0, w).date_label(0.0)),
        "trigger": d.part_info().trigger_tick.is_some(),
        "clock": d.part_info().start_ns.is_some(),
        "summary": d.summary_progress(),
        "markers_dirty": d.markers.dirty,
        "notes_dirty": d.notes_dirty,
        "origin": d.origin,
        "generation": d.generation,
    })
}

/// The marker segments as the screen offers them (`Session::marker_choices`), each segment's and the one analysed's
/// times as text (`from`, `to`).
fn marker_segments(s: &Session) -> Value {
    let m = s.marker_choices();
    let axis = s.axis();
    let row = |r: &wireskein_view::drafts::SegmentRow| {
        json!({"path": r.path, "depth": r.depth, "s": r.s, "e": r.e, "problems": r.problems,
               "from": axis.label(r.s as f64), "to": axis.label(r.e as f64)})
    };
    json!({
        "lines": m.lines,
        "dialects": m.dialects,
        "stream": m.stream,
        "asked": m.asked,
        "segment": m.segment.as_ref().map(row),
        "found": m.found.as_ref().map(|f| json!({
            "bus": f.bus, "dialect": f.dialect, "segments": f.segments, "problems": f.problems,
            "list": f.list.iter().map(row).collect::<Vec<_>>(),
        })),
    })
}

/// The callouts of the part in view: id, where (as text), the tick, a range's end (its tick and as text), the line's
/// shown name (null: the time axis), the text, the colour ("#rrggbb", null: the theme's).
fn callouts(s: &Session) -> Value {
    let Some(d) = s.doc.as_ref() else { return json!([]) };
    let axis = s.axis();
    d.callouts
        .iter()
        .map(|c| {
            json!({
                "id": c.id.0, "at": axis.label(c.t as f64), "t": c.t, "end": c.end,
                "until": c.end.map(|e| axis.label(e as f64)),
                "line": c.line.as_ref().map(|l| s.layout.full_name(l, s.lang)), "text": c.text,
                "color": c.color.map(|c| c.hex()),
                // its box made larger (pixels), and its other arrows
                "size": c.size.map(|(w, h)| [w, h]),
                "more": c.more.iter().map(|m| json!({
                    "at": axis.label(m.t as f64), "until": m.end.map(|e| axis.label(e as f64)),
                    "t": m.t, "end": m.end,
                    "line": m.line.as_ref().map(|l| s.layout.full_name(l, s.lang)),
                    "color": m.color.map(|c| c.hex()),
                })).collect::<Vec<_>>(),
            })
        })
        .collect()
}

fn measure(s: &Session) -> Value {
    let Some(d) = s.doc.as_ref() else { return Value::Null };
    let axis = s.axis();
    let hz = d.tick_hz;
    let pointer = s.hover_pulse().map(|p| {
        // a line of another recording (its index there), or of the main one
        let name = if p.reference {
            s.other(s.hover_of).and_then(|r| {
                let l = r.doc.lines.get(p.line)?;
                Some(match s.hover_of {
                    0 => format!("{} {}", tr(s, "ref.title"), l.name),
                    _ => format!("{} {}", r.doc.title, l.name),
                })
            })
        } else {
            d.lines.get(p.line).map(|l| l.name.clone())
        };
        json!({
            "line": name,
            "at": axis.label(p.t as f64),
            "level": if p.level == 1 { "H" } else { "L" },
            "width": p.width().map(|w| axis.duration(w as f64)),
            "period": p.period().map(|w| axis.duration(w as f64)),
            "freq": p.period().map(|w| fmt_freq(hz / w as f64)),
            "duty": p.duty().map(|du| format!("{:.2} %", du * 100.0)),
        })
    });
    let pair = s.cursor_measure().map(|m| {
        let span = (m.b - m.a).abs().max(1);
        json!({
            "dt": axis.duration(m.dt.abs() as f64),
            "freq": fmt_freq(m.freq(hz)),
            "lines": m.lines.iter().map(|l| {
                let more = if l.exact { "" } else { "≥" };
                json!({
                    "name": d.lines.get(l.line).map(|x| x.name.clone()),
                    "edges": format!("{more}{}", l.edges),
                    "rising": format!("{more}{}", l.rising),
                    "falling": format!("{more}{}", l.falling),
                    "duty": format!("{:.1} %", l.duty(span) * 100.0),
                })
            }).collect::<Vec<_>>(),
        })
    });
    // the other recordings' lines between the same cursors (each in its own ticks): the compared one's, and, titled,
    // those captured with it
    let others: Vec<(usize, Value)> = s
        .other_measures()
        .into_iter()
        .filter_map(|(of, m)| {
            let r = s.other(of)?;
            let span = (m.b - m.a).abs().max(1);
            let line = |l: &wireskein_view::measure::LineSpan| {
                let more = if l.exact { "" } else { "≥" };
                json!({
                    "name": r.doc.lines.get(l.line).map(|x| x.name.clone()),
                    "edges": format!("{more}{}", l.edges),
                    "rising": format!("{more}{}", l.rising),
                    "falling": format!("{more}{}", l.falling),
                    "duty": format!("{:.1} %", l.duty(span) * 100.0),
                })
            };
            let lines: Vec<Value> = m.lines.iter().map(line).collect();
            Some((of, json!({"title": r.doc.title, "lines": lines})))
        })
        .collect();
    let ref_pair = others.iter().find(|x| x.0 == 0).map(|x| x.1["lines"].clone());
    let beside_pairs: Vec<&Value> = (others.iter())
        .filter(|(of, v)| *of > 0 && v["lines"].as_array().is_some_and(|l| !l.is_empty()))
        .map(|x| &x.1)
        .collect();
    json!({
        "pointer": pointer,
        "cursors": s.cursors.iter().map(|c| c.map(|t| axis.label(t as f64))).collect::<Vec<_>>(),
        // (their ticks: where they are, for a check of it)
        "cursor_ticks": s.cursors,
        "pair": pair,
        "ref_pair": ref_pair,
        "beside_pairs": beside_pairs,
        "selection": s.selection.map(|(a, b)| json!({
            "t0": a, "t1": b,
            "from": axis.label(a as f64), "to": axis.label(b as f64), "length": axis.duration((b - a) as f64),
        })),
    })
}

/// The markers as the table below lists them (`Session::marker_rows`: time, stretch, hidden, out of the range shown).
fn markers(s: &Session) -> Value {
    serde_json::to_value(s.marker_rows()).unwrap_or_default()
}

/// The range the view is narrowed to (None: the whole recording): its ticks and "Showing 12.3 s – 12.9 s of 40 s".
fn shown(s: &Session) -> Value {
    let Some(text) = s.shown_text() else { return Value::Null };
    let (t0, t1) = s.bounds();
    json!({"t0": t0, "t1": t1, "text": text})
}

fn claims(s: &Session) -> Value {
    let Some(a) = s.analysis() else { return Value::Null };
    claims_of(s, a, &s.layout.hidden_claims)
}

/// An analysis's claims as the panel lists them (`hidden`: the claims not shown on the waveform).
fn claims_of(s: &Session, a: &wireskein_view::analysis::Analysis, hidden: &[usize]) -> Value {
    // (the main recording's buses: the reference's rows are a layer each, never hidden)
    let main = s.analysis().is_some_and(|m| std::ptr::eq(m, a));
    let rows = |i: usize| if main { s.bus_rows(i) } else { vec![] };
    json!({
        "error": a.error,
        "none": (main && a.claims.is_empty()).then(|| wireskein_view::summary::nothing_read(s)),
        "origin": format!("{:?}", a.origin),
        "claims": a.claims.iter().enumerate().map(|(i, c)| {
            let conf = c.confidence();
            let flags: Vec<String> = [
                (conf.errors, "status.error"),
                (conf.unread, "flag.unread"),
                (conf.restored, "flag.restored"),
                (conf.repaired, "flag.repaired"),
                (conf.incomplete, "flag.incomplete"),
            ]
            .iter()
            .filter(|(n, _)| *n > 0)
            .map(|(n, k)| format!("{} {n}", tr(s, k)))
            .collect();
            let verdict = match &c.verdict {
                wireskein_view::analysis::Verdict::Other(v) => v.clone(),
                v => tr(s, v.text_key()),
            };
            json!({
                "title": c.title(),
                "protocol": c.protocol,
                "status": c.verdict.status() as u8,
                "verdict": verdict,
                "score": c.score,
                "flags": flags,
                "roles": c.roles,
                // what is said of it: the hints as the core makes them, its baud rate for the form
                "not": wireskein_view::hints::Hint::not_claim(c),
                "one_bus": wireskein_view::hints::Hint::group_of_claim(c),
                "baud": c.params.get("baud"),
                "layers": c.layers.iter().map(|l| json!({"name": l.name, "len": l.len()})).collect::<Vec<_>>(),
                // where it took its bits (`reads`: marked on its clock's lane): how many, and the first ones
                "reads": c.reads.as_ref().map(|r| json!({
                    "clock": r.clock, "rise": r.rise, "n": r.t.len(),
                    "head": r.t.iter().take(16).collect::<Vec<_>>(),
                })),
                "hidden": hidden.contains(&i),
                // its rows on the waveform, a tick each in its details (`Command::HideRow`)
                "rows": rows(i),
            })
        }).collect::<Vec<_>>(),
    })
}

fn jobs(s: &Session) -> Value {
    s.jobs()
        .iter()
        .rev()
        .take(60)
        .map(|j| {
            let (state, live, err) = match &j.state {
                JobState::Pending => ("job.pending", true, None),
                JobState::Running => ("job.running", true, None),
                JobState::Done => ("job.done", false, None),
                JobState::Cancelled => ("job.cancelled", false, None),
                JobState::Failed(e) => ("job.failed", false, Some(e.clone())),
            };
            json!({
                "id": j.id.0,
                "kind": tr(s, j.kind.text_key()),
                "label": j.label,
                "state": tr(s, state),
                "live": live,
                "error": err,
                "progress": j.progress,
            })
        })
        .collect()
}

fn lists(s: &Session) -> Value {
    s.lists
        .iter()
        .map(|l| {
            json!({
                "id": l.id.0,
                "claim": l.claim,
                "layer": l.layer,
                "hidden": l.hidden,
                "filter": l.filter,
                "sort": l.sort,
                "follow": l.follow,
                "radix": l.radix,
                // whether that changes anything it shows
                "in_radix": s.list_in_radix(l.id),
                "columns": s.list_columns(l.id),
                "all_columns": s.analysis().and_then(|a| l.layer(a)).map(|y| y.columns.clone()).unwrap_or_default(),
                // what it offers to choose from and what is chosen (`listpick`: the buses as chips, the layers
                // of the one chosen, confirmed or candidates)
                "pick": s.list_pick(l.id),
            })
        })
        .collect()
}

/// The recordings captured with the one open: what `Session::other` calls each, its title, what was read of it (null
/// until it is done).
fn beside(s: &Session) -> Value {
    let one = |(of, r): (usize, &wireskein_view::compare::Reference)| {
        let claims = r.doc.analysis.as_ref();
        json!({
            "of": of,
            "title": r.doc.title,
            "claims": claims.map(|a| claims_of(s, a, &r.layout.hidden_claims)),
        })
    };
    s.others().filter(|(of, _)| *of > 0).map(one).collect()
}

/// The compared recording: its title, how it is aligned, where its tick 0 falls, its markers and the main one's
/// (to align by a pair).
fn reference(s: &Session) -> Value {
    use wireskein_view::compare::AlignBy;
    let Some(r) = &s.reference else { return Value::Null };
    let hz = s.doc.as_ref().map(|d| d.tick_hz).unwrap_or(r.doc.tick_hz);
    let axis = wireskein_view::time::TimeAxis::new(hz);
    let by = match &r.by {
        AlignBy::Auto => "auto",
        AlignBy::File => "file",
        AlignBy::Clock => "clock",
        AlignBy::Wall => "wall",
        AlignBy::Markers { .. } => "markers",
        AlignBy::Offset { .. } => "offset",
    };
    let marks = |m: &wireskein_view::markers::MarkerSet| {
        m.iter()
            .map(|x| json!({"id": x.id, "name": x.name}))
            .collect::<Vec<_>>()
    };
    json!({
        "title": r.doc.title,
        "by": by,
        "by_text": tr(s, r.by.text_key()),
        "offset_s": r.offset / hz,
        "offset": format!("{}{}", if r.offset < 0.0 { "−" } else { "+" }, axis.duration(r.offset.abs())),
        "scale": r.scale,
        // its math lines: its own file's (how many it has), else the main one's
        "math_own": r.math_own,
        "own_math": r.own_math.len(),
        // its threshold lines: its own file's (how many it has), else the main one's
        "derived_own": r.derived_own,
        "own_derived": r.own_derived.len(),
        "markers": marks(&r.doc.markers),
        "main_markers": s.doc.as_ref().map(|d| marks(&d.markers)).unwrap_or_default(),
        "differences": differences(s, r),
        // its analysis (null until it is done) and whether it runs
        "claims": s.reference_analysis().map(|a| claims_of(s, a, &r.layout.hidden_claims)),
        "analysing": s.reference_analysing(),
        // its digital lines (their names, and as the lists write them), and each of the main one's with the one it is
        // compared with
        "lines": r.doc.lines.iter().map(|l| json!({
            "key": l.name, "name": s.compared_name(&l.name, true),
        })).collect::<Vec<_>>(),
        "pairs": s.diff_pairs().iter().map(|p| json!({
            "main": p.main, "name": s.compared_name(&p.main, false), "reference": p.reference, "by_name": p.by_name,
        })).collect::<Vec<_>>(),
    })
}

/// The differences of the two (`compare::Differences`): the tolerance (the user's or the default), how many, the
/// one shown, why there are none, and at most `DIFF_ROWS` of them for the list (around the one shown).
fn differences(s: &Session, r: &wireskein_view::compare::Reference) -> Value {
    const DIFF_ROWS: usize = 200;
    let Some(main) = s.doc.as_ref() else { return Value::Null };
    let default_s = wireskein_view::compare::default_tolerance_s(main, &r.doc);
    let progress = s
        .jobs()
        .into_iter()
        .find(|j| j.kind == wireskein_view::job::JobKind::Compare)
        .filter(|j| matches!(j.state, JobState::Pending | JobState::Running))
        .map(|j| j.progress);
    let axis = s.axis();
    let head = json!({
        "tolerance_s": s.diff_tolerance_s.unwrap_or(default_s),
        "default": s.diff_tolerance_s.is_none(),
        "finding": s.differences.is_none(),
        "progress": progress,
    });
    let Some(d) = &s.differences else { return head };
    let why = if d.lines.is_empty() {
        Some("ref.no_common")
    } else if d.span.is_none() {
        Some("ref.no_overlap")
    } else if d.items.is_empty() {
        Some("ref.no_diffs")
    } else {
        None
    };
    let from = s.difference.unwrap_or(0).saturating_sub(DIFF_ROWS / 2);
    let mut out = head;
    let o = out.as_object_mut().expect("an object");
    o.insert("count".into(), json!(d.items.len()));
    o.insert("truncated".into(), json!(d.truncated));
    o.insert("shown".into(), json!(s.difference));
    o.insert("why".into(), json!(why.map(|k| tr(s, k))));
    o.insert("from".into(), json!(from));
    o.insert(
        "items".into(),
        d.items
            .iter()
            .enumerate()
            .skip(from)
            .take(DIFF_ROWS)
            .map(|(i, x)| {
                json!({"i": i, "name": x.name, "ref_name": x.ref_name, "shown": s.difference_name(x), "at": axis.label(x.t0 as f64),
                       "len": axis.duration((x.t1 - x.t0) as f64)})
            })
            .collect::<Vec<_>>()
            .into(),
    );
    out
}

fn run(s: &Session) -> Value {
    let Some(r) = &s.run else { return Value::Null };
    json!({
        "dir": r.dir,
        "summary": r.summary,
        "worst": tr(s, r.worst().text_key()),
        "ng": r.worst() == wireskein_view::run::RunStatus::Ng,
        "verified": r.verified,
        "verifying": s.run_progress(),
        "error": r.error,
        "captures": r.captures,
        "here": s.file_name(),
        // each result listed (NG only, sorted: `Session::run_results`) with the section it shows (an index of
        // "sections": on its capture, as the desktop app's table finds it), the section with its capture's file and
        // part (another capture to open first)
        "results": s.run_results().into_iter().map(|x| json!({
            "path": x.path, "capture": x.capture, "check": x.check, "status": tr(s, x.status.text_key()),
            "ng": x.status == wireskein_view::run::RunStatus::Ng, "reason": x.reason,
            "section": r.sections.iter().position(|sc| {
                sc.path == x.path && (x.capture.is_none() || sc.file == x.capture) && sc.file.is_some()
            }),
        })).collect::<Vec<_>>(),
        // the recording's own verdicts beside the run's (`Session::run_vs_recorded`)
        "compare": s.run_vs_recorded().iter().map(|x| json!({
            "path": x.path, "check": x.check, "differs": x.differs(),
            "run": x.run.map(|st| tr(s, st.text_key())), "recorded": x.recorded.map(|st| tr(s, st.text_key())),
            "run_ng": x.run == Some(wireskein_view::run::RunStatus::Ng),
            "recorded_ng": x.recorded == Some(wireskein_view::run::RunStatus::Ng),
            "run_reason": x.run_reason, "recorded_reason": x.recorded_reason,
        })).collect::<Vec<_>>(),
        "sections": r.sections.iter().map(|x| json!({
            "path": x.path, "file": x.file, "part": x.part, "status": tr(s, x.status.text_key()), "why": x.why,
            "ng": x.status == wireskein_view::run::RunStatus::Ng,
        })).collect::<Vec<_>>(),
    })
}

/// What the undo and the redo would do (`undo::Edit::what`; null: nothing), and their buttons' labels.
fn edits(s: &Session) -> Value {
    json!({
        "undo": s.undo_name(), "redo": s.redo_name(),
        "undo_label": s.edit_label(true), "redo_label": s.edit_label(false),
    })
}

/// No run open: the verdicts the recording keeps, a check a row (`Session::verdict_rows`), or null when it keeps
/// none.
fn verdicts(s: &Session) -> Value {
    if !s.sections_recorded() {
        return Value::Null;
    }
    let parts = s.doc.as_ref().is_some_and(|d| d.parts.len() > 1);
    json!({
        "parts": parts,
        "rows": s.verdict_rows().iter().map(|x| json!({
            "section": x.section, "part": x.part, "here": x.here, "at": x.at, "length": x.length, "path": x.path,
            "status": tr(s, x.status.text_key()), "ng": x.status == wireskein_view::run::RunStatus::Ng,
            "check": x.check, "reason": x.reason,
        })).collect::<Vec<_>>(),
    })
}

/// The summary of the results (`summary`): its document, its rows as the panel shows them in the session's language,
/// and what tells a recording opened anew (`summary::opened_key`: the screen brings the panel forward).
fn summary(s: &Session) -> Value {
    let sum = wireskein_view::summary::Summary::of_session(s);
    json!({
        "doc": sum.to_json(),
        "rows": sum.rows(s.lang),
        "key": wireskein_view::summary::opened_key(s),
    })
}

/// The roles found for each channel ("SPI CLK"), or what a line in no bus does ("servo"), as said beside its name (a
/// channel without one left out).
fn tags(s: &Session) -> Value {
    use wireskein_view::lane_info::{does_tag, moving_lines, roles_of, tag};
    let Some(a) = s.analysis() else { return json!({}) };
    let moving = moving_lines(a);
    s.layout
        .channels
        .iter()
        .filter_map(|c| {
            let mut t = tag(&roles_of(a, &c.key), c.shown_name());
            if t.is_empty() {
                t = (moving.get(c.key.as_str()).and_then(|d| does_tag(d, s.lang))).unwrap_or_default();
            }
            let t = t.trim_matches(['(', ')']);
            (!t.is_empty()).then(|| (c.key.clone(), json!(t)))
        })
        .collect::<serde_json::Map<_, _>>()
        .into()
}

/// The screen as docs/design.md §6 has it, for the web to draw as the desktop app does: the ribbon's tabs and
/// bands, the tab a selection marks, the fields of the band shown (`fields`: what each offers and sends), the
/// line of results, the channels' and the buses' tables, each lane's label marks, where each panel is, and the
/// top line's summary of the next capture.
/// The panels a browser has, by the names the automation API has for them.
const PANELS: &[&str] = &[
    "wave", "list", "summary", "measure", "markers", "channels", "claims", "search", "jobs", "info", "decode", "keys",
    "capture", "run", "compare", "perf", "stats", "periods", "pattern", "terminal", "analysis", "delays", "spectrum",
    "xy", "persist", "auto", "detail", "tools", "drafts",
];

fn screen(s: &Session) -> Value {
    let table = s.chan_table();
    let (parts, said) = s.capture_summary();
    let recorded = s.doc.is_some();
    // where each panel is in the fixed arrangement, by the names this frontend has for them
    let places: serde_json::Map<String, Value> = PANELS
        .iter()
        .map(|k| (k.to_string(), json!(wireskein_view::ribbon::place_of(k))))
        .collect();
    let bottoms: serde_json::Map<String, Value> = {
        use wireskein_view::ribbon::Bottom;
        use wireskein_view::text::tr;
        [
            ("results", Bottom::Results),
            ("channels", Bottom::Channels),
            ("buses", Bottom::Buses),
            ("text", Bottom::Text),
        ]
        .into_iter()
        .map(|(k, b)| {
            let said = json!({
                "name": tr(b.text_key(), s.lang),
                "tip": tr(b.tip_key(), s.lang),
                "settings": b.settings(),
                "help": s.bottom_help(&b),
            });
            (k.to_string(), said)
        })
        .collect()
    };
    json!({
        "screen": s.screen,
        "lists_open": s.lists_open(),
        "places": places,
        // the lists below: each one's name, what it is in a sentence, whether it is a table of settings, and the
        // line it says while it has nothing to show (`Session::bottom_help`)
        "bottoms": bottoms,
        "ribbon": s.ribbon(),
        // the card of the channels chosen, while it is open (`chancard`: a lane's label pressed)
        "chan_card": s.chan_card(),
        "fields": s.field_models(s.screen.tab),
        // the lanes' height as the line over a waveform shows it (the "View" tab's field: one model)
        "lane_height": s.lane_height(),
        "result_line": s.result_line(),
        // what stands in the waveform's middle while a capture has given no sample yet (null: nothing)
        "wave_note": s.wave_note(),
        "lane_marks": if recorded { s.lane_marks(&table) } else { vec![] },
        "chan_bulk": s.chan_bulk(),
        // the rows ticked in the table are changed together (`Command::EditChannels` with their keys)
        "chan_table": table,
        "bus_table": s.bus_table(),
        "capture_summary": {"parts": parts, "said": said},
        // what the start screen says under its "Capture"
        "start_said": s.start_said(),
        // the first key of "Capture" and "Stop", for the buttons of the top line
        "capture_keys": {"start": s.key_text("capture.start"), "stop": s.key_text("capture.stop")},
    })
}

/// The state the panels show.
pub fn state(s: &Session) -> Value {
    let mut out = json!({
        // the core this was built with
        "version": env!("CARGO_PKG_VERSION"),
        "license": env!("CARGO_PKG_LICENSE"),
        // where Help leads ({key, url})
        "help": wireskein_view::links::help(s.lang),
        "summary": summary(s),
        // the screen's sides, as the desktop app draws them: "Results", the details of what is chosen, the capture
        // settings on the bar (and whether "Capture" there starts one now), the roles found beside the channels' names
        "results": wireskein_view::results::Results::of(s),
        "detail": s.detail(),
        "quick": s.quick(),
        "quick_ready": s.quick_ready(),
        // why "Capture" is greyed ({step, text}; null: it can start), and a count that goes up when one asked for
        // could not start (the screen shows the setting to put right)
        "capture_blocked": s.capture_blocked(),
        "capture_nudge": s.capture.nudge,
        // the captures started so far (the number in their recordings' names): the page tells its other tabs' cores
        // (`captures_seen`), so that no two of its recordings share a name
        "captures": wireskein_view::capture::captures(),
        "tags": tags(s),
        // where the pointer is (else cursor A), as the ruler writes it
        "at": s.hover.map(|h| h.0).or(s.cursors[0].map(|t| t as f64))
            .filter(|_| s.doc.is_some()).map(|t| s.axis().label(t)),
        // the start screen (no recording open; the web's recent files are the page's own, `web/src/recent.ts`) and the capture side's
        // settings (`start::setup_view`)
        "start": wireskein_view::start::start_view(s, &[]),
        "setup": wireskein_view::start::setup_view(s),
        "lang": s.lang,
        // every language there is, as the settings list them
        "langs": wireskein_view::Lang::all().map(|l| json!({"code": l.code(), "name": l.name()})).collect::<Vec<_>>(),
        "doc": doc(s),
        "layout": s.layout,
        "views": s.views.iter().map(|v| json!({
            "id": v.id.0, "linked": v.linked, "follow": v.follow, "back": v.back.len(), "focus": v.id == s.focus,
            // the ticks at its edges (what a zoom kept in place is read from them)
            "t0": v.vp.t0, "t1": v.vp.t1(),
        })).collect::<Vec<_>>(),
        "time_base": time_base(s.time_base),
        "markers": markers(s),
        // the channels a marker can be on: [name in the recording, name on the screen]
        "marker_lines": s.marker_lines(),
        "markers_hidden": {"all": s.markers_hidden, "n": s.n_markers_hidden()},
        "shown": shown(s),
        "callouts": callouts(s),
        // the channels picked (`Command::PickChannels`)
        "picked": s.picked,
        "snap": s.snap,
        "auto_reload": s.auto_reload,
        "measure": measure(s),
        "search": {"query": s.search.query, "count": s.search.count, "cur": s.search.cur},
        "lists": lists(s),
        "item": s.item,
        "claims": claims(s),
        "manual": s.manual.iter().map(|b| json!({"protocol": b.protocol, "pins": b.pins, "params": b.params})).collect::<Vec<_>>(),
        // the reading steered: the hints as chips, the terminals and what they can show
        "hints": s.hints.iter().map(|h| json!({"label": h.label(s.lang), "hint": h})).collect::<Vec<_>>(),
        "terminals": s.terminals.iter().map(|t| json!({
            "id": t.id.0, "source": t.source, "filter": t.filter, "follow": t.follow, "hex": t.hex,
            // the results list whose text view it is (not a panel of its own: `ListModel::text`)
            "of_list": t.of_list.map(|l| l.0),
            "shown": s.analysis().and_then(|a| t.source_in(a)),
        })).collect::<Vec<_>>(),
        // the definitions the analysis reads (in the browser: files chosen, `AddDefinitionFiles`), each protocol
        // table and marker dialect with what it did (or why not), as the drafts' rows
        "definitions": s.definitions.iter().zip(s.definition_rows()).map(|(d, rows)| json!({
            "dir": d.dir, "devices": d.devices, "error": d.error,
            "packs": d.packs.iter().map(|(rel, _)| rel).collect::<Vec<_>>(),
            "tables": rows.iter().map(|r| json!({
                "path": r.path,
                "lines": r.lines(s.lang).into_iter().map(|(tone, text)| json!({"tone": tone, "text": text})).collect::<Vec<_>>(),
            })).collect::<Vec<_>>(),
        })).collect::<Vec<_>>(),
        // the definitions written here, each with what it did (or why not), as the desktop app lists them
        "drafts": s.draft_rows().iter().map(|r| json!({
            "path": r.path,
            "lines": r.lines(s.lang).into_iter().map(|(tone, text)| json!({"tone": tone, "text": text})).collect::<Vec<_>>(),
        })).collect::<Vec<_>>(),
        // the marker segments (§18.151): the stream's choices, the stream found and its segments (their times as the
        // axis says them), the segment analysed
        "marker_segments": marker_segments(s),
        "term_sources": s.terminal_sources().into_iter().map(|(src, title)| json!({"source": src, "title": title})).collect::<Vec<_>>(),
        "jobs": jobs(s),
        "busy": s.busy(),
        "progress": {
            "summary": s.progress(wireskein_view::job::JobKind::Summary),
            "analysis": s.progress(wireskein_view::job::JobKind::Analysis),
        },
        "error": s.last_error,
        "run": run(s),
        "run_ng_only": s.run_ng_only,
        "run_sort": s.run_sort,
        "csv_every": s.csv_every,
        // the ticks analyzed alone (None: all of the part)
        "analysis_range": s.doc.as_ref().and_then(|d| d.analysis_range).map(|(a, b)| {
            let axis = s.axis();
            json!({"t0": a, "t1": b, "from": axis.label(a as f64), "to": axis.label(b as f64), "length": axis.duration((b - a) as f64)})
        }),
        "verdicts": verdicts(s),
        "reference": reference(s),
        "beside": beside(s),
        "edits": edits(s),
        "unsaved": s.unsaved().map(|u| json!({"title": u.title, "capture": u.capture, "markers": u.markers, "notes": u.notes, "settings": u.settings, "moved": u.moved})),
        // something would be lost by closing: what is unsaved, or a capture under way
        "at_stake": s.at_stake(),
        "confirm": s.confirm().map(|c| {
            use wireskein_view::session::{Reason, Then};
            json!({
                // why: "unsaved" (save / discard / cancel) or "changed" (the file changed where it is since it was
                // fetched: overwrite / a download / cancel)
                "reason": match c.reason {
                    Reason::Unsaved => "unsaved",
                    Reason::Changed => "changed",
                    Reason::Capturing => "capturing",
                },
                "title": c.unsaved.title,
                "capture": c.unsaved.capture,
                "other_format": c.unsaved.other_format,
                "markers": c.unsaved.markers,
                "notes": c.unsaved.notes,
                "settings": c.unsaved.settings,
                "moved": c.unsaved.moved,
                "cancel": c.can_cancel(),
                "then": match &c.then {
                    Then::Quit => "quit",
                    Then::OpenCaptured => "captured",
                    Then::Command(_) => "command",
                    Then::Stay => "stay",
                },
            })
        }),
    });
    // (a JSON object's fields: the screen's beside the panels')
    if let (Some(o), Value::Object(more)) = (out.as_object_mut(), screen(s)) {
        o.extend(more);
    }
    out
}
