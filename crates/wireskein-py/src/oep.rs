//! Capturing for Python: `capture_source` runs one capture from a source `<kind>:<address>` by its kind's driver
//! (wireskein-sources: `oep`, `demo`), `oep_capture` one from an OEP probe as oep-client-python's `acquire.capture_at`
//! does, `source_list` the devices that can be seen, `oep_assemble` puts a stream's pushes together (for a test that
//! gives the frames).

use pyo3::exceptions::{
    PyConnectionError, PyFileNotFoundError, PyOSError, PyRuntimeError, PyTimeoutError, PyValueError,
};
use pyo3::prelude::*;
use pyo3::types::PyBytes;
use serde_json::Value;
use wireskein_capture::{Error, Mode, Request};

/// A data push as a test gives it: (position, data, (segment position, samples, start_ns, uncertainty) or None).
type Push = (u64, Vec<u8>, Option<(u64, u64, u64, u64)>);

fn py_err(e: Error) -> PyErr {
    match e {
        Error::Value(m) => PyValueError::new_err(m),
        Error::NotFound(m) => PyFileNotFoundError::new_err(m),
        Error::Timeout(m) => PyTimeoutError::new_err(m),
        Error::Io(m) => PyOSError::new_err(m),
        Error::Connection(m) => PyConnectionError::new_err(m),
        e => PyRuntimeError::new_err(e.to_string()),
    }
}

fn bad(what: &str) -> PyErr {
    PyValueError::new_err(format!("request: {what}"))
}

/// wireskein.sources.Request (as JSON) -> wireskein_capture::Request.
fn request(v: &Value) -> PyResult<Request> {
    let s = |k: &str| v.get(k).and_then(|x| x.as_str());
    let u = |k: &str| v.get(k).and_then(|x| x.as_u64());
    let f = |k: &str| v.get(k).and_then(|x| x.as_f64());
    let pair = |x: &Value| -> Option<(String, String)> {
        let a = x.as_array()?;
        Some((a.first()?.as_str()?.to_string(), a.get(1)?.as_str()?.to_string()))
    };
    let channels = v
        .get("channels")
        .and_then(|c| c.as_array())
        .ok_or_else(|| bad("channels"))?
        .iter()
        .map(|c| pair(c).ok_or_else(|| bad("channels: [name, id]")))
        .collect::<PyResult<Vec<_>>>()?;
    let mut r = Request::new(
        channels,
        u("rate_hz").ok_or_else(|| bad("rate_hz"))?,
        u("samples").unwrap_or(0),
    );
    r.trigger = v
        .get("trigger")
        .filter(|t| !t.is_null())
        .map(|t| pair(t).ok_or_else(|| bad("trigger")))
        .transpose()?;
    // an analog channel's trigger: (name, kind, volts)
    r.trigger_volts = v
        .get("trigger")
        .and_then(|t| t.as_array())
        .and_then(|a| a.get(2))
        .and_then(|x| x.as_f64());
    if let Some(list) = v.get("analog").and_then(|x| x.as_array()) {
        for a in list {
            let a = a.as_array().ok_or_else(|| bad("analog: [name, id, frontend]"))?;
            let name = a.first().and_then(|x| x.as_str()).ok_or_else(|| bad("analog: name"))?;
            let id = a.get(1).and_then(|x| x.as_str()).ok_or_else(|| bad("analog: id"))?;
            let fe = a.get(2).and_then(|x| x.as_u64()).map(|x| x as u8);
            r.analog.push((name.to_string(), id.to_string(), fe));
        }
    }
    r.analog_rate_hz = u("analog_rate_hz");
    r.analog_samples = u("analog_samples");
    r.pretrigger = u("pretrigger");
    r.arm_now = s("arm") == Some("now");
    r.timeout_s = f("timeout_s").unwrap_or(10.0);
    if let Some(res) = v.get("resolution").and_then(|x| x.as_object()) {
        for (name, how) in res {
            let a = how.as_array().ok_or_else(|| bad("resolution"))?;
            let mode = a.first().and_then(|m| m.as_str()).ok_or_else(|| bad("resolution"))?;
            let d = a.get(1).and_then(|d| d.as_u64()).ok_or_else(|| bad("resolution"))?;
            r.resolution.push((name.clone(), (mode.to_string(), d)));
        }
    }
    r.mode = Mode::parse(s("mode").unwrap_or("oneshot")).map_err(py_err)?;
    // a software trigger for a stream: {spec, pretrigger, post, count, ring_bytes}
    r.soft_trigger = match v.get("soft_trigger") {
        None | Some(Value::Null) => None,
        Some(t) => Some(wireskein_capture::soft::SoftTrigger::from_json(t).map_err(|e| bad(&e))?),
    };
    r.duration_s = f("duration_s");
    r.segments = u("segments");
    r.on_loss_stop = s("on_loss").unwrap_or("stop") == "stop";
    r.keep = wireskein_capture::Keep::parse(s("keep").unwrap_or("all")).map_err(py_err)?;
    r.spool_dir = s("spool_dir").map(Into::into);
    r.glitch_filter_ns = u("glitch_filter_ns").map(|x| x as u32);
    r.threshold_v = f("threshold_v");
    // a UART link's rates (None: the record decides; []: the boot speed)
    r.fast = match v.get("fast") {
        None | Some(Value::Null) => None,
        Some(Value::Array(a)) => Some(
            a.iter()
                .map(|x| x.as_u64().map(|x| x as u32).ok_or_else(|| bad("fast: rates")))
                .collect::<PyResult<Vec<_>>>()?,
        ),
        Some(_) => return Err(bad("fast: null or a list of rates")),
    };
    Ok(r)
}

/// One capture from `source`, taken on a thread of its own while this one listens for Ctrl-C (a signal's handler is
/// Python's: it runs only when asked for): the first stops the capture as the app's stop does - a stream ends there -
/// and is given back beside what was taken, a second ends the call at once.
fn taken(
    py: Python<'_>,
    source: &str,
    req: &Request,
    owner: &str,
) -> PyResult<(wireskein_capture::Acquired, Option<PyErr>)> {
    let ctl = wireskein_capture::Ctl::new();
    let (source, req, owner) = (source.to_string(), req.clone(), owner.to_string());
    heeding(py, ctl.stop_flag(), move || {
        wireskein_sources::capture(&source, &req, &owner, &ctl)
    })
}

/// `work` on a thread of its own while this one listens for Ctrl-C, which sets `stop` (`taken`).
fn heeding<T: Send + 'static>(
    py: Python<'_>,
    stop: std::sync::Arc<std::sync::atomic::AtomicBool>,
    work: impl FnOnce() -> wireskein_capture::Result<T> + Send + 'static,
) -> PyResult<(T, Option<PyErr>)> {
    let (tell, told) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let _ = tell.send(work());
    });
    // (a receiver is one thread's: lent to the closure through a lock)
    let told = std::sync::Mutex::new(told);
    let mut heard = None;
    loop {
        let got = py.detach(|| {
            told.lock()
                .map(|r| r.recv_timeout(std::time::Duration::from_millis(50)))
                .map_err(|_| ())
        });
        match got {
            Ok(Ok(r)) => return r.map(|a| (a, heard)).map_err(py_err),
            Ok(Err(std::sync::mpsc::RecvTimeoutError::Timeout)) => {}
            _ => return Err(PyRuntimeError::new_err("the capture's thread ended without an answer")),
        }
        if let Err(e) = py.check_signals() {
            if heard.is_some() {
                return Err(e);
            }
            stop.store(true, std::sync::atomic::Ordering::SeqCst);
            heard = Some(e);
        }
    }
}

/// A stream's lines in pieces on disk joined, a file a line (Python's `OnDisk` reads one).
fn joined(py: Python<'_>, mut a: wireskein_capture::Acquired) -> PyResult<wireskein_capture::Acquired> {
    py.detach(|| a.join_pieces()).map_err(py_err)?;
    Ok(a)
}

fn out<'py>(py: Python<'py>, a: &wireskein_capture::Acquired) -> (String, Vec<Bound<'py, PyBytes>>) {
    let (doc, datas) = wireskein_capture::to_doc(a);
    (doc.to_string(), datas.iter().map(|d| PyBytes::new(py, d)).collect())
}

/// oep_capture(address, request_json, owner) -> (doc_json, [bytes]): one capture from the probe at `address`
/// (oep://UNIT_ID[?via=usb|bulk|tcp:HOST:PORT] or tcp://HOST:PORT), its lease taken as `owner`. The doc: tick_hz,
/// meta, one_part, samples, layout, lost, temp_dir and the parts, each channel's data an index into the list or a
/// file's path (a stream's, under temp_dir: the caller removes it once written).
#[pyfunction]
pub fn oep_capture<'py>(
    py: Python<'py>,
    address: &str,
    request_json: &str,
    owner: &str,
) -> PyResult<(String, Vec<Bound<'py, PyBytes>>)> {
    let v: Value = serde_json::from_str(request_json).map_err(|e| bad(&e.to_string()))?;
    let req = request(&v)?;
    let got = py
        .detach(|| wireskein_oep::capture_at(address, &req, owner))
        .map_err(|e| py_err(e.into()))?;
    let got = joined(py, got)?;
    Ok(out(py, &got))
}

/// capture_source(source, request_json, owner) -> (doc_json, [bytes]): one capture from `source` (`<kind>:<address>`,
/// the kind choosing the driver: oep, demo), held as `owner`; the doc as oep_capture's. Ctrl-C: the capture stopped,
/// what it left on disk removed, and KeyboardInterrupt.
#[pyfunction]
pub fn capture_source<'py>(
    py: Python<'py>,
    source: &str,
    request_json: &str,
    owner: &str,
) -> PyResult<(String, Vec<Bound<'py, PyBytes>>)> {
    let v: Value = serde_json::from_str(request_json).map_err(|e| bad(&e.to_string()))?;
    let req = request(&v)?;
    let (got, stopped) = taken(py, source, &req, owner)?;
    if let Some(e) = stopped {
        if let Some(d) = &got.temp_dir {
            let _ = std::fs::remove_dir_all(d);
        }
        return Err(e);
    }
    let got = joined(py, got)?;
    Ok(out(py, &got))
}

/// capture_file(source, request_json, out, owner, note=None, preset_json=None) -> (lines_json, failed, stopped): one
/// capture
/// from `source` written to `out` as `wireskein-rs capture` writes it (`wireskein_capture::to_capture` with its
/// source and asked rate, `wireskein_io::write`: a WireSkein file, else by its suffix), `note` kept in a WireSkein
/// file; with `preset_json` (a preset's form, `wireskein_view::capture::Settings`) the request the app makes of it
/// (`request_of`: the link's `fast` and `timeout_s` from `request_json`) and the entries it keeps (what to measure, the
/// pass conditions: `plan::entry_files`). Its lines as `capture` says them (`said`: [[on stderr, text], ...]) and
/// whether data was lost; stopped: by Ctrl-C, what was taken till then written.
#[pyfunction]
#[pyo3(signature = (source, request_json, out, owner, note=None, preset_json=None))]
pub fn capture_file(
    py: Python<'_>,
    source: &str,
    request_json: &str,
    out: std::path::PathBuf,
    owner: &str,
    note: Option<&str>,
    preset_json: Option<&str>,
) -> PyResult<(String, bool, bool)> {
    let v: Value = serde_json::from_str(request_json).map_err(|e| bad(&e.to_string()))?;
    let given = request(&v)?;
    let (mut req, entries) = match preset_json {
        Some(p) => {
            let s: wireskein_view::capture::Settings =
                serde_json::from_str(p).map_err(|e| PyValueError::new_err(format!("--preset: {e}")))?;
            let mut r = wireskein_view::capture::request_of(&s, None, wireskein_view::Lang::En)
                .map_err(|p| PyValueError::new_err(p.text))?;
            r.fast = given.fast.clone();
            r.timeout_s = given.timeout_s;
            (r, wireskein_view::plan::entry_files(&s))
        }
        None => (given, vec![]),
    };
    let tally = req.keep == wireskein_capture::Keep::Losses;
    if tally && !out.extension().is_some_and(|e| e.eq_ignore_ascii_case("json")) {
        return Err(PyValueError::new_err(format!(
            "--keep losses writes a tally of the stream's losses (JSON), not a recording: name the output .json ({})",
            out.display()
        )));
    }
    if req.mode == Mode::Stream && !tally {
        let full = std::path::absolute(&out).map_err(|e| PyOSError::new_err(e.to_string()))?;
        req.spool_dir = full.parent().map(std::path::PathBuf::from);
    }
    let (got, stopped) = taken(py, source, &req, owner)?;
    let stopped = stopped.is_some();
    let mut extra = serde_json::Map::new();
    extra.insert("source".into(), serde_json::json!(source));
    extra.insert("requested_rate".into(), serde_json::json!(req.rate_hz));
    if tally {
        // a tally's document: nothing on disk to remove
        py.detach(|| wireskein_capture::tally::write(&got, &out, &extra))
            .map_err(|e| PyOSError::new_err(e.to_string()))?;
        let s = wireskein_capture::said::said(&out, &req, &got, false);
        return Ok((serde_json::json!(s.lines).to_string(), s.failed, stopped));
    }
    let written = py.detach(|| {
        // the record put together on disk, the stream's files removed as they are made into it (§86)
        let w = wireskein_capture::write_spending(&got, &out, &extra, &entries).map_err(|e| e.to_string());
        if let Some(d) = &got.temp_dir {
            let _ = std::fs::remove_dir_all(d);
        }
        w
    });
    written.map_err(PyOSError::new_err)?;
    let wsk = wireskein_io::sniff_path(&out).is_some_and(|k| k == wireskein_io::Kind::WireSkein);
    if let Some(n) = note.filter(|_| wsk) {
        wireskein_io::attach::note(&out, &wireskein_io::j::J::from(n), &[])
            .map_err(|e| PyOSError::new_err(e.to_string()))?;
    }
    let s = wireskein_capture::said::said(&out, &req, &got, wsk);
    Ok((serde_json::json!(s.lines).to_string(), s.failed, stopped))
}

/// capture_files(jobs_json, owner) -> (told_json, stopped): the captures of `jobs` ([{source, request, out, note}]) at
/// the same time, each written to its file and laid onto the first by the clock (`Registry::capture_files`); how each
/// went: [[[[on stderr, text], ...], failed], ...].
#[pyfunction]
pub fn capture_files(py: Python<'_>, jobs_json: &str, owner: &str) -> PyResult<(String, bool)> {
    let v: Value = serde_json::from_str(jobs_json).map_err(|e| bad(&e.to_string()))?;
    let mut jobs = vec![];
    for j in v.as_array().ok_or_else(|| bad("jobs: a list"))? {
        let text = |k: &str| j.get(k).and_then(Value::as_str);
        jobs.push(wireskein_capture::together::Job {
            source: text("source").ok_or_else(|| bad("jobs: source"))?.into(),
            req: request(j.get("request").unwrap_or(&Value::Null))?,
            out: text("out").ok_or_else(|| bad("jobs: out"))?.into(),
            note: text("note").map(String::from),
            extras: vec![],
        });
    }
    let stop = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let (flag, how) = (stop.clone(), wireskein_capture::Open::new(owner));
    let (told, stopped) = heeding(py, stop, move || {
        wireskein_sources::builtin().capture_files(&jobs, &how, &flag)
    })?;
    let told: Vec<Value> = told.iter().map(|t| serde_json::json!([t.lines, t.failed])).collect();
    Ok((serde_json::json!(told).to_string(), stopped.is_some()))
}

/// report_begin(by, command, to=None): a device is about to be asked something: what is said to it is kept, for a report
/// (`wireskein_capture::report`).
#[pyfunction]
#[pyo3(signature = (by, command, to=None))]
pub fn report_begin(by: &str, command: Vec<String>, to: Option<std::path::PathBuf>) -> PyResult<()> {
    wireskein_capture::report::begin(by, &command, to.as_deref()).map_err(py_err)
}

/// report_end(problem=None) -> [line]: it has ended (`problem`: what the program says it ended in): the report written
/// where one is due, and what to say of it.
#[pyfunction]
#[pyo3(signature = (problem=None))]
pub fn report_end(problem: Option<&str>) -> Vec<String> {
    if let Some(p) = problem {
        wireskein_capture::report::trouble(p);
    }
    wireskein_capture::report::end()
}

/// source_kinds() -> [kind]: the kinds of device known (each a driver).
#[pyfunction]
pub fn source_kinds() -> Vec<String> {
    wireskein_sources::builtin()
        .kinds()
        .iter()
        .map(|k| k.to_string())
        .collect()
}

/// source_list(kind=None) -> JSON: {"found": [{source, label, facts}], "failed": [[kind, why]]}, the devices that
/// can be seen now.
#[pyfunction]
#[pyo3(signature = (kind=None))]
pub fn source_list(py: Python<'_>, kind: Option<&str>) -> PyResult<String> {
    let (found, failed) = py.detach(|| wireskein_sources::builtin().list(kind)).map_err(py_err)?;
    let doc = serde_json::json!({
        "found": found.iter().map(|f| f.to_json()).collect::<Vec<_>>(),
        "failed": failed.iter().map(|(k, e)| serde_json::json!([k, e.to_string()])).collect::<Vec<_>>(),
    });
    Ok(doc.to_string())
}

/// source_settled(source) -> JSON or None: what `source` is set to itself, where it has settings of its own (an
/// oscilloscope): {"channels": [id], "analog": [id], "rate_hz", "samples"}.
#[pyfunction]
pub fn source_settled(py: Python<'_>, source: &str) -> PyResult<Option<String>> {
    let got = py
        .detach(|| wireskein_sources::scope::settled(source))
        .map_err(py_err)?;
    Ok(got.map(|s| {
        serde_json::json!({"channels": s.channels, "analog": s.analog, "rate_hz": s.rate_hz, "samples": s.samples})
            .to_string()
    }))
}

/// oep_assemble(config_json, pushes, write_pos=None) -> (doc_json, [bytes]): a stream's data pushes put together as
/// oep_capture does - config: names, ids, rate [num, den], format 0 (width, positions) or 1 (also block, raw_roles,
/// reduced [[role, carriage, D]]), on_loss; pushes: (position, data, (segment position, samples, start_ns,
/// uncertainty) or None) in the order they came; write_pos: an error stop's.
#[pyfunction]
#[pyo3(signature = (config_json, pushes, write_pos=None))]
pub fn oep_assemble<'py>(
    py: Python<'py>,
    config_json: &str,
    pushes: Vec<Push>,
    write_pos: Option<u64>,
) -> PyResult<(String, Vec<Bound<'py, PyBytes>>)> {
    use wireskein_capture::spool::Format;
    use wireskein_oep::blocks::Blocks;
    let c: Value = serde_json::from_str(config_json).map_err(|e| bad(&e.to_string()))?;
    let list = |k: &str| -> Vec<u64> {
        c.get(k)
            .and_then(|x| x.as_array())
            .map(|a| a.iter().filter_map(|x| x.as_u64()).collect())
            .unwrap_or_default()
    };
    let names: Vec<String> = c
        .get("names")
        .and_then(|x| x.as_array())
        .map(|a| a.iter().filter_map(|x| x.as_str().map(String::from)).collect())
        .unwrap_or_default();
    let ids: Vec<u16> = list("ids").into_iter().map(|x| x as u16).collect();
    let rate = list("rate");
    let rate = (*rate.first().unwrap_or(&1), *rate.get(1).unwrap_or(&1));
    let width = c.get("width").and_then(|x| x.as_u64()).unwrap_or(8) as usize;
    let positions: Vec<usize> = list("positions").into_iter().map(|x| x as usize).collect();
    let format = if c.get("format").and_then(|x| x.as_u64()) == Some(1) {
        let reduced = c
            .get("reduced")
            .and_then(|x| x.as_array())
            .map(|a| {
                a.iter()
                    .filter_map(|r| {
                        let r = r.as_array()?;
                        Some((
                            r.first()?.as_u64()? as usize,
                            (r.get(1)?.as_u64()? as u8, r.get(2)?.as_u64()? as usize),
                        ))
                    })
                    .collect()
            })
            .unwrap_or_default();
        Format::Blocks(std::sync::Arc::new(Blocks {
            raw_roles: list("raw_roles").into_iter().map(|x| x as usize).collect(),
            reduced,
            block: c.get("block").and_then(|x| x.as_u64()).unwrap_or(0) as usize,
            width,
            positions,
        }))
    } else {
        Format::Packed { width, positions }
    };
    let stop = c.get("on_loss").and_then(|x| x.as_str()).unwrap_or("stop") == "stop";
    let pushes: Vec<_> = pushes
        .into_iter()
        .map(|(p, d, i)| {
            (
                p,
                d,
                i.map(
                    |(position, samples, start_ns, unc)| wireskein_capture::spool::SegmentInfo {
                        position,
                        samples,
                        start_ns,
                        start_uncertainty_ns: unc,
                    },
                ),
            )
        })
        .collect();
    let (parts, lost) = py
        .detach(|| wireskein_capture::save::assemble_pushes(names, ids, rate, format, stop, &pushes, write_pos))
        .map_err(py_err)?;
    let channels = parts.first().map(|p| p.channels.clone()).unwrap_or_default();
    let a = wireskein_capture::Acquired {
        tick_hz: rate,
        channels,
        meta: Default::default(),
        parts: Some(parts),
        lost,
        layout: "timeline".into(),
        temp_dir: None,
        samples: None,
    };
    Ok(out(py, &a))
}

/// oep_hid_read(reports) -> (bytes, losses): HID reports (each its payload, the report ID off) read back into the
/// length-prefixed frames as wireskein-oep's HID transport does (whole frames only; a report found missing or broken
/// drops the frame begun) - for a test beside oep-client-python's HidReportStream.
#[pyfunction]
pub fn oep_hid_read<'py>(py: Python<'py>, reports: Vec<Vec<u8>>) -> (Bound<'py, PyBytes>, u64) {
    let mut r = wireskein_oep::hid::Reports::default();
    let out: Vec<u8> = reports.iter().flat_map(|x| r.take(x)).collect();
    (PyBytes::new(py, &out), r.losses)
}

/// oep_hid_write(data, output_size) -> [bytes]: length-prefixed frames as the output reports wireskein-oep sends
/// (count, first, the bytes, zeros).
#[pyfunction]
pub fn oep_hid_write<'py>(py: Python<'py>, data: Vec<u8>, output_size: usize) -> PyResult<Vec<Bound<'py, PyBytes>>> {
    if output_size <= wireskein_oep::hid::HEAD {
        return Err(PyValueError::new_err("output_size: more than the report's head (4)"));
    }
    Ok(wireskein_oep::hid::Writer::default()
        .reports(&data, output_size)
        .iter()
        .map(|r| PyBytes::new(py, r))
        .collect())
}

/// oep_take_raw(address, spec_json) -> (doc_json, [bytes]): a capture whose data a WireSkein file does not hold yet
/// (formats 2-4, oep-if-capture §1) as wireskein-oep takes and reads it - for a test beside oep-client-python's
/// capture_blocks. spec: {"analog": bool, "plan": [[role, channel]], "mode", "rate", "samples", "segments",
/// "data_format", "carriage": [[role, kind, d]], "clock": [role, edge, qualifier role or null, level], "block_max",
/// "timeout_s"}. The doc: the configure answer (format, block, width, positions, slot, offset, bits, order, rate,
/// samples, timebase, external_clock) and each segment (position, samples, flags) with its data read: "blocks"
/// (format 2: first, samples, channels [[role, {kind, d, values, mins, maxs, sums}]]), "states" (format 3: [[ticks,
/// state]]) or "wrong" (format 4: [[offset, length]] of the bytes not the counter); the segments' bytes in order.
#[pyfunction]
pub fn oep_take_raw<'py>(
    py: Python<'py>,
    address: &str,
    spec_json: &str,
) -> PyResult<(String, Vec<Bound<'py, PyBytes>>)> {
    use serde_json::json;
    use wireskein_oep::formats;
    let v: Value = serde_json::from_str(spec_json).map_err(|e| PyValueError::new_err(format!("spec: {e}")))?;
    let u = |k: &str| v.get(k).and_then(|x| x.as_u64());
    let list = |k: &str| -> Vec<Vec<u64>> {
        v.get(k)
            .and_then(|x| x.as_array())
            .map(|a| {
                a.iter()
                    .map(|r| {
                        r.as_array()
                            .map(|r| r.iter().map(|x| x.as_u64().unwrap_or(0)).collect())
                            .unwrap_or_default()
                    })
                    .collect()
            })
            .unwrap_or_default()
    };
    let plan: Vec<(u8, u16)> = list("plan").iter().map(|r| (r[0] as u8, r[1] as u16)).collect();
    let mut s = wireskein_oep::capture::Setting {
        mode: u("mode").unwrap_or(1) as u8,
        rate: u("rate").ok_or_else(|| bad("rate"))?,
        samples: u("samples"),
        segments: u("segments"),
        data_format: u("data_format").map(|x| x as u8),
        block_max: u("block_max").map(|x| x as u32),
        roles: plan.iter().map(|(r, _)| *r as usize).collect(),
        ..Default::default()
    };
    s.carriage = list("carriage")
        .iter()
        .map(|r| (r[0] as usize, (r[1] as u8, r[2] as usize)))
        .collect();
    if let Some(c) = v.get("clock").and_then(|x| x.as_array()) {
        let n = |i: usize| c.get(i).and_then(|x| x.as_u64()).map(|x| x as u8);
        s.clock = Some((n(0).unwrap_or(0), n(1).unwrap_or(0), n(2), n(3).unwrap_or(0)));
    }
    let analog = v.get("analog").and_then(|x| x.as_bool()).unwrap_or(false);
    let timeout = std::time::Duration::from_secs_f64(v.get("timeout_s").and_then(|x| x.as_f64()).unwrap_or(10.0));
    let (cfg, segs) = py
        .detach(|| formats::take_raw(address, analog, &plan, &s, "wireskein test", timeout))
        .map_err(|e| py_err(e.into()))?;
    let mut docs = vec![];
    for (seg, data) in &segs {
        let mut d = json!({"position": seg.position, "samples": seg.samples, "flags": seg.flags});
        match cfg.format {
            formats::FORMAT_ANALOG_BLOCKS => {
                let blocks = cfg.analog_blocks().expect("format 2").read(data, seg.samples as usize);
                let blocks = blocks.map_err(|e| py_err(e.into()))?;
                d["blocks"] = blocks
                    .iter()
                    .map(|b| {
                        json!({"first": b.first, "samples": b.samples, "channels": b.channels.iter().map(|(k, p)| {
                            json!([k, {"kind": p.kind, "d": p.d, "values": p.values, "mins": p.mins, "maxs": p.maxs,
                                       "sums": p.sums}])
                        }).collect::<Vec<_>>()})
                    })
                    .collect();
            }
            formats::FORMAT_STATE_TIMED => {
                let st =
                    formats::read_state_timed(data, seg.samples as usize, cfg.width).map_err(|e| py_err(e.into()))?;
                d["states"] = json!(st);
            }
            formats::FORMAT_TEST_COUNTER => d["wrong"] = json!(formats::test_counter_wrong(data, seg.position)),
            _ => {}
        }
        docs.push(d);
    }
    let doc = json!({
        "config": {"format": cfg.format, "block": cfg.block, "width": cfg.width, "positions": cfg.positions,
                   "slot": cfg.slot, "offset": cfg.offset, "bits": cfg.bits, "order": cfg.order,
                   "rate": [cfg.rate.0, cfg.rate.1], "samples": cfg.samples, "timebase": cfg.timebase,
                   "external_clock": cfg.external_clock},
        "segments": docs,
    });
    Ok((doc.to_string(), segs.iter().map(|(_, d)| PyBytes::new(py, d)).collect()))
}
