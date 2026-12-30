//! The driver against a stand-in for Saleae's server: the published interface's calls answered over real HTTP/2, a
//! capture made up and written out as Logic 2's binary export.

use super::*;
use bytes::Bytes;
use std::sync::{Arc, Mutex};
use wireskein_capture::parts::Chan;

/// How the stand-in behaves, and what it was asked.
#[derive(Default)]
struct Stand {
    /// a capture ends only when stopped (a trigger that never comes)
    never: bool,
    /// a capture breaks off with these words
    breaks: Option<&'static str>,
    /// it cannot write a capture out
    mute: bool,
    /// the capture's length instead of what was asked, seconds
    lasts: Option<f64>,
    asked: Mutex<Vec<(String, Vec<u8>)>>,
}

impl Stand {
    fn messages(&self, method: &str) -> Vec<Vec<u8>> {
        let all = self.asked.lock().unwrap();
        all.iter().filter(|a| a.0 == method).map(|a| a.1.clone()).collect()
    }
}

fn numbers(b: &[u8]) -> Vec<u32> {
    b.iter().map(|x| *x as u32).collect() // (each below 128: a byte)
}

/// D0: 1 kHz from low, D1: always high, any other low; A1: 1 V then, at half way, -2 V. From 5 s of its clock.
fn export(dir: &Path, set: &[u8], seconds: f64, rates: (f64, f64)) {
    let begin = 5.0f64;
    for k in numbers(field(set, 1).map_or(&[], |f| f.bytes())) {
        let half = 0.0005;
        let times: Vec<f64> = match k {
            0 => (1..)
                .map(|i| begin + ((i as f64 * half) * rates.0).round() / rates.0)
                .take_while(|t| *t < begin + seconds)
                .collect(),
            _ => vec![],
        };
        let mut b = b"<SALEAE>".to_vec();
        b.extend([0u32, 0, (k == 1) as u32].iter().flat_map(|x| x.to_le_bytes()));
        b.extend([begin, begin + seconds].iter().flat_map(|x| x.to_le_bytes()));
        b.extend((times.len() as u64).to_le_bytes());
        b.extend(times.iter().flat_map(|x| x.to_le_bytes()));
        std::fs::write(dir.join(format!("digital_{k}.bin")), b).unwrap();
    }
    for k in numbers(field(set, 2).map_or(&[], |f| f.bytes())) {
        let n = (seconds * rates.1).round() as u64;
        let mut b = b"<SALEAE>".to_vec();
        b.extend([0u32, 1].iter().flat_map(|x| x.to_le_bytes()));
        b.extend(begin.to_le_bytes());
        b.extend([rates.1 as u64, 1, n].iter().flat_map(|x| x.to_le_bytes()));
        b.extend((0..n).flat_map(|i| if i < n / 2 { 1.0f32 } else { -2.0 }.to_le_bytes()));
        std::fs::write(dir.join(format!("analog_{k}.bin")), b).unwrap();
    }
}

/// An MSO's line as the stand-in writes it: its kind of `export`'s lines, with a name nobody told.
fn export_mso(dir: &Path, channels: &[u8], seconds: f64, rate: f64) {
    let all = fields(channels);
    assert_eq!(all.len(), 1, "a line at a time");
    let c = all[0].1.bytes();
    let of = |b: &[u8], k| field(b, k).map_or(0, |f| f.int() as u32);
    let (kind, k) = match (field(c, 1), field(c, 2)) {
        (Some(s), _) if of(s.bytes(), 2) == 1 => (2, of(s.bytes(), 1)),
        (Some(s), _) => (1, of(s.bytes(), 1)),
        (_, Some(p)) => (1, of(p.bytes(), 2)),
        _ => panic!("no line"),
    };
    export(dir, &Message::default().ints(kind, &[k]).0, seconds, (1e9, rate));
    let one = std::fs::read_dir(dir).unwrap().next().unwrap().unwrap().path();
    std::fs::rename(one, dir.join("Some name.bin")).unwrap();
}

async fn answer(st: &Stand, method: &str, m: &[u8]) -> std::result::Result<Message, String> {
    let device = |id: &str, kind, sim| Message::default().text(1, id).int(2, kind).int(3, sim);
    let ok = Message::default();
    let stopped = || !st.messages("StopCapture").is_empty();
    Ok(match method {
        "GetAppInfo" => ok.bytes(1, &Message::default().text(2, "2.4.51").0),
        "GetDevices" => {
            // (a probe of one wire a line on port 1, one of two on port 3)
            let probe = |port, kind| Message::default().int(1, port).int(2, kind).0;
            let has = Message::default().bytes(1, &probe(1, 1)).bytes(1, &probe(3, 2));
            let mut got = ok
                .bytes(1, &device("ABC123", 5, 0).0)
                .bytes(1, &device("MSO1", 7, 0).bytes(4, &has.0).0);
            if field(m, 1).is_some() {
                got = got.bytes(1, &device("F4241", 6, 1).0);
            }
            got
        }
        "StartCapture" => {
            let set = field(m, 2).or(field(m, 4)).unwrap().bytes();
            if field(set, 2).is_some_and(|r| r.int() == 1234) {
                return Err("10: 1234 S/s is not supported: use 1000000 or 10000000".into());
            }
            ok.bytes(1, &Message::default().int(1, 7).0)
        }
        "WaitCapture" => {
            if let Some(words) = st.breaks {
                return Err(words.into());
            }
            while st.never && !stopped() {
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
            ok
        }
        "ExportRawDataBinary" => {
            if st.mute {
                return Err("21: nothing to export".into());
            }
            let start = st.messages("StartCapture").pop().unwrap();
            let how = field(&start, 3).unwrap().bytes();
            if let Some(set) = field(&start, 4) {
                let scope = field(set.bytes(), 1);
                let rate = scope.and_then(|s| field(s.bytes(), 3)).map_or(0.0, |r| r.int() as f64);
                let timed = field(how, 3).and_then(|t| field(t.bytes(), 1)).map(|d| d.double());
                let both = |t: &[u8]| (1..3).map(|k| field(t, k).map_or(0.0, |d| d.double())).sum::<f64>();
                let s = timed.or(field(how, 5).map(|t| both(t.bytes()))).unwrap();
                let to = PathBuf::from(field(m, 2).unwrap().text());
                export_mso(&to, field(m, 5).unwrap().bytes(), s, rate);
                return Ok(ok);
            }
            let set = field(&start, 2).unwrap().bytes();
            let asked = field(how, 3).and_then(|t| field(t.bytes(), 1)).map(|d| d.double());
            let trim = field(how, 4).and_then(|t| field(t.bytes(), 3)).map(|d| d.double());
            let rate = |n| field(set, n).map_or(0.0, |r| r.int() as f64);
            let to = PathBuf::from(field(m, 2).unwrap().text());
            let lines = field(m, 3).unwrap().bytes();
            let s = st.lasts.or(asked).or(trim).unwrap_or(0.25);
            export(&to, lines, s, (rate(2), rate(3)));
            ok
        }
        "StopCapture" | "CloseCapture" => ok,
        other => return Err(format!("{other}: not a call of this service")),
    })
}

async fn serve(st: Arc<Stand>, l: tokio::net::TcpListener) {
    while let Ok((s, _)) = l.accept().await {
        let st = st.clone();
        tokio::spawn(async move {
            let Ok(mut conn) = h2::server::handshake(s).await else {
                return;
            };
            while let Some(Ok((req, mut back))) = conn.accept().await {
                let st = st.clone();
                tokio::spawn(async move {
                    let method = req.uri().path().rsplit('/').next().unwrap().to_string();
                    let mut body = req.into_body();
                    let mut m = vec![];
                    while let Some(Ok(b)) = body.data().await {
                        let _ = body.flow_control().release_capacity(b.len());
                        m.extend_from_slice(&b);
                    }
                    let m = m[5..].to_vec();
                    st.asked.lock().unwrap().push((method.clone(), m.clone()));
                    let got = answer(&st, &method, &m).await;
                    let head = http::Response::builder().header("content-type", "application/grpc");
                    let Ok(got) = got.map_err(|words| {
                        // (a refusal has no body: its status is in the headers)
                        let r = http::Response::builder()
                            .header("grpc-status", "10")
                            .header("grpc-message", words.replace('%', "%25"))
                            .body(());
                        let _ = back.send_response(r.unwrap(), true);
                    }) else {
                        return;
                    };
                    let Ok(mut out) = back.send_response(head.body(()).unwrap(), false) else {
                        return;
                    };
                    let mut b = vec![0u8];
                    b.extend((got.0.len() as u32).to_be_bytes());
                    b.extend(got.0);
                    let _ = out.send_data(Bytes::from(b), false);
                    let mut t = http::HeaderMap::new();
                    t.insert("grpc-status", "0".parse().unwrap());
                    let _ = out.send_trailers(t);
                });
            }
        });
    }
}

/// The stand-in on a port of its own, for as long as the test runs.
fn stand(st: Stand) -> (Arc<Stand>, Saleae) {
    let st = Arc::new(st);
    let l = std::net::TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
    l.set_nonblocking(true).unwrap();
    let port = l.local_addr().unwrap().port();
    let of = st.clone();
    std::thread::spawn(move || {
        runtime()
            .unwrap()
            .block_on(async { serve(of, tokio::net::TcpListener::from_std(l).unwrap()).await })
    });
    (st, Saleae { port: Some(port) })
}

fn req(lines: &[&str], rate: u64, samples: u64) -> Request {
    let own = |s: &&str| (format!("L{s}"), s.to_string());
    Request::new(lines.iter().map(own).collect(), rate, samples)
}

fn take(d: &Saleae, r: &Request) -> Result<Acquired> {
    d.open("", &Open::new("test"))?.capture(r, &Ctl::new())
}

fn bits(a: &Acquired, k: usize) -> Vec<u8> {
    let Chan::Bits { data, n, .. } = &a.channels[k] else {
        panic!("no logic line")
    };
    let b = data.bytes().unwrap();
    (0..*n as usize).map(|i| b[i / 8] >> (i % 8) & 1).collect()
}

/// The stand-in kept up for a while on `WIRESKEIN_SALEAE_PORT`, to try the command lines and the app against:
/// `WIRESKEIN_SALEAE_PORT=10431 cargo test -p wireskein-sources -- --ignored a_stand_in_to_try`.
#[test]
#[ignore = "a server to try the programs against, for two minutes"]
fn a_stand_in_to_try() {
    let port = Saleae::default().port();
    let l = std::net::TcpListener::bind((Ipv4Addr::LOCALHOST, port)).unwrap();
    l.set_nonblocking(true).unwrap();
    runtime().unwrap().block_on(async {
        let l = tokio::net::TcpListener::from_std(l).unwrap();
        let up = serve(Arc::new(Stand::default()), l);
        let _ = tokio::time::timeout(Duration::from_secs(120), up).await;
    });
}

#[test]
fn an_address_is_a_serial_and_a_port() {
    assert_eq!(parse_address("").unwrap(), (None, None, Map::new()));
    let (id, port, set) = parse_address("ABC?port=10500&buffer_mb=64").unwrap();
    assert_eq!((id.as_deref(), port), (Some("ABC"), Some(10500)));
    assert_eq!(set["buffer_mb"], 64);
    assert!(parse_address("ABC?port=x").is_err());
    // a setting is the device's to know, and to take
    let (st, d) = stand(Stand::default());
    let open = |a: &str| d.open(a, &Open::new("test"));
    for (bad, why) in [
        ("ABC123?range_v=5", "range_v: not a setting of this device (port, "),
        ("ABC123?buffer_mb=no", "buffer_mb: "),
    ] {
        let e = open(bad).err().unwrap().to_string();
        assert!(e.contains(why), "{e}");
    }
    let r = req(&["D0"], 1_000_000, 100);
    open("ABC123?buffer_mb=64").unwrap().capture(&r, &Ctl::new()).unwrap();
    let m = st.messages("StartCapture").pop().unwrap();
    assert_eq!(field(field(&m, 3).unwrap().bytes(), 1).unwrap().int(), 64);
}

#[test]
fn no_server_is_no_device_in_a_list_and_words_when_opened() {
    let l = std::net::TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
    let d = Saleae {
        port: Some(l.local_addr().unwrap().port()),
    };
    drop(l);
    assert_eq!(d.list().unwrap(), []);
    let e = d.open("", &Open::new("test")).err().unwrap().to_string();
    assert!(
        e.contains("start Logic 2") && e.contains("logic_automation_server"),
        "{e}"
    );
}

#[test]
fn the_real_devices_it_knows_are_listed() {
    let (_, d) = stand(Stand::default());
    let got = d.list().unwrap();
    // (not the one only simulated)
    assert_eq!(got.len(), 2);
    assert_eq!(got[0].label, "Saleae Logic Pro 8 [ABC123]");
    assert!(got[0].source.starts_with("saleae:ABC123"));
    assert_eq!(got[0].facts["channels"], 8);
    // its inputs as logic lines, and two probes of four
    assert_eq!(got[1].label, "Saleae Logic MSO [MSO1]");
    assert_eq!(got[1].facts["channels"], 12);
}

#[test]
fn a_device_is_opened_by_its_serial_the_simulated_too() {
    let (_, d) = stand(Stand::default());
    let mut of = d.open("f4241", &Open::new("test")).unwrap();
    let f = of.facts();
    assert_eq!(
        (f["model"].as_str(), f["server"].as_str()),
        (Some("Saleae Logic Pro 16"), Some("2.4.51"))
    );
    assert_eq!(f["simulated"], true);
    let caps = of.caps().unwrap();
    assert_eq!(caps.lines.len(), 32);
    assert_eq!(caps.max_rate(4, true), Some(500_000_000));
    assert_eq!(caps.max_rate(5, true), Some(250_000_000));
    let e = d.open("NONE", &Open::new("test")).err().unwrap().to_string();
    assert!(e.contains("ABC123") && !e.contains("F4241"), "{e}");
}

#[test]
fn a_one_shot_is_as_long_as_asked() {
    let (st, d) = stand(Stand::default());
    let mut r = req(&["D0", "D1"], 1_000_000, 10_000);
    r.threshold_v = Some(0.9);
    r.glitch_filter_ns = Some(100);
    let a = take(&d, &r).unwrap();
    assert_eq!((a.tick_hz, a.samples, a.lost.len()), ((1_000_000, 1), Some(10_000), 0));
    let b = bits(&a, 0);
    assert_eq!((b[499], b[500], b[999], b[1000]), (0, 1, 1, 0));
    assert!(bits(&a, 1).iter().all(|x| *x == 1));
    assert_eq!(a.meta["probe"]["threshold_v"], 0.9);
    assert_eq!(a.meta["probe_channels"]["LD0"], "D0");
    // what it was told, by the published numbers
    let m = st.messages("StartCapture").pop().unwrap();
    assert_eq!(field(&m, 1).unwrap().text(), "ABC123");
    let set = field(&m, 2).unwrap().bytes();
    assert_eq!(field(field(set, 1).unwrap().bytes(), 1).unwrap().bytes(), [0, 1]);
    assert_eq!(field(set, 2).unwrap().int(), 1_000_000);
    assert_eq!(field(set, 3), None);
    assert_eq!(field(set, 4).unwrap().double(), 1.8);
    assert_eq!(fields(set).iter().filter(|f| f.0 == 5).count(), 2);
    let timed = field(field(&m, 3).unwrap().bytes(), 3).unwrap().bytes();
    assert!((0.01..0.012).contains(&field(timed, 1).unwrap().double()));
    // and its memory let go
    assert_eq!(field(&st.messages("CloseCapture")[0], 1).unwrap().int(), 7);
}

#[test]
fn a_trigger_keeps_what_is_asked_before_it() {
    let (st, d) = stand(Stand::default());
    let mut r = req(&["D1", "D0"], 1_000_000, 4_000);
    r.trigger = Some(("LD0".into(), "fall".into()));
    r.pretrigger = Some(1_000);
    let a = take(&d, &r).unwrap();
    assert_eq!((a.samples, a.lost.len()), (Some(4_000), 0));
    assert_eq!(a.meta["trigger_tick"], 1_000);
    let m = st.messages("StartCapture").pop().unwrap();
    let t = field(field(&m, 3).unwrap().bytes(), 4).unwrap().bytes();
    assert_eq!(field(t, 1).unwrap().int(), 2);
    assert!((field(t, 2).unwrap().double() - 0.003).abs() < 1e-12);
    assert!((field(t, 3).unwrap().double() - 0.004).abs() < 1e-12);
    assert_eq!(field(t, 4), None); // (line 0)
}

#[test]
fn a_trigger_that_never_comes_is_a_timeout() {
    let (st, d) = stand(Stand {
        never: true,
        ..Stand::default()
    });
    let mut dev = d.open("", &Open::new("test")).unwrap();
    let mut r = req(&["D0"], 1_000_000, 1_000);
    r.trigger = Some(("LD0".into(), "rise".into()));
    r.timeout_s = 0.1;
    let e = dev.capture(&r, &Ctl::new()).unwrap_err();
    assert_eq!(e, Error::Timeout("Saleae: no trigger came in 0.1 s (--timeout)".into()));
    assert_eq!(
        (st.messages("StopCapture").len(), st.messages("CloseCapture").len()),
        (1, 1)
    );
    // stopped by hand: what the server has is kept, and said not to be whole
    st.asked.lock().unwrap().clear();
    r.timeout_s = 10.0;
    let ctl = Ctl::new();
    let c = ctl.clone();
    std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(300));
        c.stop();
    });
    let a = dev.capture(&r, &ctl).unwrap();
    assert_eq!((a.samples, a.lost.len()), (Some(1_000), 1));
    assert!(!a.meta.contains_key("trigger_tick"));
}

#[test]
fn analog_lines_come_as_voltages_at_their_own_rate() {
    let (st, d) = stand(Stand::default());
    let mut r = req(&["D0"], 1_000_000, 10_000);
    r.analog = vec![("V".into(), "A1".into(), None)];
    r.analog_rate_hz = Some(125_000);
    let a = take(&d, &r).unwrap();
    let Chan::Analog(v) = &a.channels[1] else {
        panic!("no analog line")
    };
    assert_eq!((v.n, v.rate, v.t0), (1_250, Ratio::int(125_000), Ratio::int(0)));
    let at = |k: usize| u32::from_le_bytes(v.data[4 * k..4 * k + 4].try_into().unwrap()) as i64 - ANALOG_ZERO;
    assert_eq!((at(0), at(1_249)), (1_000_000, -2_000_000));
    let m = st.messages("StartCapture").pop().unwrap();
    assert_eq!(field(field(&m, 2).unwrap().bytes(), 3).unwrap().int(), 125_000);
    // alone: its own rate is the capture's clock
    let mut r = req(&[], 1_000_000, 10_000);
    r.analog = vec![("V".into(), "A1".into(), None)];
    r.analog_rate_hz = Some(125_000);
    let a = take(&d, &r).unwrap();
    assert_eq!((a.tick_hz, a.samples), ((125_000, 1), Some(1_250)));
}

#[test]
fn a_stream_is_kept_on_the_disk() {
    let (st, d) = stand(Stand::default());
    let mut r = req(&["D0"], 1_000_000, 0);
    r.mode = Mode::Stream;
    r.duration_s = Some(0.05);
    let a = take(&d, &r).unwrap();
    assert_eq!((a.samples, a.lost.len()), (Some(50_000), 0));
    let dir = a.temp_dir.clone().unwrap();
    let b = bits(&a, 0);
    assert_eq!((b[49_499], b[49_500]), (0, 1));
    // (the server's own files are gone)
    assert!(!dir.join("digital_0.bin").exists());
    a.discard();
    assert!(!dir.exists());
    // until stopped: ended by a stop, and what the server let go of is said
    let ctl = Ctl::new();
    let c = ctl.clone();
    std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(200));
        c.stop();
    });
    r.duration_s = Some(wireskein_capture::soft::UNTIL_STOPPED_S);
    let a = d.open("", &Open::new("test")).unwrap().capture(&r, &ctl).unwrap();
    assert_eq!((a.samples, a.lost.len()), (Some(250_000), 0));
    assert!(!st.messages("StopCapture").is_empty() && st.messages("WaitCapture").len() == 1);
    a.discard();
}

#[test]
fn what_was_taken_before_a_failure_is_kept_as_a_loss() {
    let (_, d) = stand(Stand {
        breaks: Some("52: the buffer is full (100% used)"),
        lasts: Some(0.004),
        ..Stand::default()
    });
    let a = take(&d, &req(&["D0"], 1_000_000, 10_000)).unwrap();
    assert_eq!((a.samples, a.lost.len()), (Some(4_000), 1));
    assert_eq!(a.lost[0].reason, "Saleae: the buffer is full (100% used)");
    // nothing to write out: the server's reason for the end is what is said
    let (_, d) = stand(Stand {
        breaks: Some("51: the device was unplugged"),
        mute: true,
        ..Stand::default()
    });
    let e = take(&d, &req(&["D0"], 1_000_000, 10_000)).unwrap_err();
    assert_eq!(e.to_string(), "Saleae: the device was unplugged");
}

#[test]
fn a_refusal_is_said_in_the_servers_words() {
    let (_, d) = stand(Stand::default());
    let e = take(&d, &req(&["D0"], 1_234, 100)).unwrap_err().to_string();
    assert_eq!(e, "Saleae: 1234 S/s is not supported: use 1000000 or 10000000");
    // before it is asked: what it cannot do at all
    let mut r = req(&["D0"], 1_000_000, 100);
    r.trigger = Some(("LD0".into(), "high".into()));
    assert!(take(&d, &r).is_err());
    assert!(take(&d, &req(&["D9"], 1_000_000, 100)).is_err());
}

#[test]
fn a_long_lines_bits_are_written_a_piece_at_a_time() {
    let n = AT_ONCE + 100;
    let edges = [10, AT_ONCE as i64 - 1, AT_ONCE as i64 + 3];
    let p = std::env::temp_dir().join(format!("wireskein-saleae-bits-{}", std::process::id()));
    write_bits(0, &edges, n, &p).unwrap();
    let got = std::fs::read(&p).unwrap();
    let _ = std::fs::remove_file(&p);
    assert!(got == bits_of(0, &edges, n));
}

#[test]
fn an_msos_lines_are_its_inputs_and_its_probes() {
    let (st, d) = stand(Stand::default());
    let mut dev = d.open("MSO1?range_v=20&probe=1", &Open::new("test")).unwrap();
    let caps = dev.caps().unwrap();
    let ids: Vec<&str> = caps.lines.iter().map(|l| l.id.as_str()).collect();
    assert_eq!(
        ids.join(" "),
        "S0 S1 S2 S3 P1.0 P1.1 P1.2 P1.3 P3.0 P3.1 P3.2 P3.3 A0 A1 A2 A3"
    );
    let own = |k: &str| caps.options.iter().find(|o| o.key == k).unwrap().default.clone();
    assert_eq!((own("range_v"), own("offset_v")), (json!(20), json!(2.5)));
    let mut r = req(&["S0", "P1.1", "P3.0"], 1_000_000, 10_000);
    r.analog = vec![("V".into(), "A1".into(), None)];
    r.analog_rate_hz = Some(125_000);
    r.threshold_v = Some(0.9);
    r.glitch_filter_ns = Some(100);
    let a = dev.capture(&r, &Ctl::new()).unwrap();
    assert_eq!((a.samples, a.lost.len(), a.channels.len()), (Some(10_000), 0, 4));
    let b = bits(&a, 0);
    assert_eq!((b[499], b[500], b[999], b[1000]), (0, 1, 1, 0));
    assert!(bits(&a, 1).iter().all(|x| *x == 1));
    let pins: Vec<u16> = a
        .channels
        .iter()
        .filter_map(|c| match c {
            Chan::Bits { pin, .. } => Some(*pin),
            _ => None,
        })
        .collect();
    assert_eq!(pins, [0, 9, 16]);
    let Chan::Analog(v) = &a.channels[3] else {
        panic!("no analog line")
    };
    assert_eq!((v.n, v.rate), (1_250, Ratio::int(125_000)));
    // what it was told, by the published numbers
    let m = st.messages("StartCapture").pop().unwrap();
    assert_eq!((field(&m, 1).unwrap().text(), field(&m, 2)), ("MSO1".into(), None));
    let set = field(&m, 4).unwrap().bytes();
    let scope = field(set, 1).unwrap().bytes();
    let input = field(scope, 1).unwrap().bytes();
    let volts: Vec<f64> = (2..5).map(|k| field(input, k).unwrap().double()).collect();
    assert_eq!((field(input, 1).unwrap().int(), volts), (1, vec![20.0, 2.5, 1.0]));
    assert_eq!((field(input, 5).unwrap().int(), field(input, 6).unwrap().int()), (1, 1));
    let level = field(scope, 2).unwrap().bytes();
    let at = |k| field(level, k).unwrap().double();
    assert!((at(2) - 1.0).abs() < 1e-12 && (at(3) - 0.8).abs() < 1e-12 && at(5) == 100.0 * 1e-9);
    assert_eq!(field(scope, 3).unwrap().int(), 125_000);
    let ports: Vec<&[u8]> = fields(set).iter().filter(|f| f.0 == 2).map(|f| f.1.bytes()).collect();
    let single = field(ports[0], 2).unwrap().bytes();
    assert_eq!(
        (field(ports[0], 1).unwrap().int(), field(single, 1).unwrap().double()),
        (1, 0.9)
    );
    let pair = field(field(ports[1], 3).unwrap().bytes(), 1).unwrap().bytes();
    assert_eq!((field(pair, 4).unwrap().int(), field(pair, 5).unwrap().int()), (1, 1));
}

#[test]
fn an_msos_trigger_is_on_a_logic_line_or_a_voltage() {
    let (st, d) = stand(Stand::default());
    let mut dev = d.open("mso1", &Open::new("test")).unwrap();
    let mut r = req(&["P1.0"], 1_000_000, 4_000);
    r.trigger = Some(("LP1.0".into(), "fall".into()));
    r.pretrigger = Some(1_000);
    let a = dev.capture(&r, &Ctl::new()).unwrap();
    assert_eq!((a.samples, a.lost.len()), (Some(4_000), 0));
    assert_eq!(a.meta["trigger_tick"], 1_000);
    let how = |m: &[u8]| field(field(m, 3).unwrap().bytes(), 5).unwrap().bytes().to_vec();
    let t = how(&st.messages("StartCapture").pop().unwrap());
    assert!((field(&t, 1).unwrap().double() - 0.001).abs() < 1e-12);
    assert!((field(&t, 2).unwrap().double() - 0.003).abs() < 1e-12);
    let on = field(&t, 3).unwrap().bytes();
    assert_eq!(field(on, 1).unwrap().int(), 2);
    let probe = field(field(on, 2).unwrap().bytes(), 2).unwrap().bytes();
    assert_eq!((field(probe, 1).unwrap().int(), field(probe, 2)), (1, None));
    // a voltage through a level
    let mut r = req(&[], 1_000_000, 4_000);
    r.analog = vec![("V".into(), "A1".into(), None)];
    r.trigger = Some(("V".into(), "rise".into()));
    r.trigger_volts = Some(1.2);
    r.pretrigger = Some(1_000);
    let a = dev.capture(&r, &Ctl::new()).unwrap();
    assert_eq!((a.samples, a.meta["trigger_tick"].as_i64()), (Some(4_000), Some(1_000)));
    let t = how(&st.messages("StartCapture").pop().unwrap());
    let on = field(&t, 4).unwrap().bytes();
    assert_eq!(field(on, 2).unwrap().double(), 1.2);
    assert_eq!(field(field(on, 4).unwrap().bytes(), 1).unwrap().int(), 1);
    // (the analyzers have none on a voltage)
    let e = d.open("ABC123", &Open::new("test")).unwrap().capture(&r, &Ctl::new());
    assert!(e.unwrap_err().to_string().contains("on a logic line"));
}
