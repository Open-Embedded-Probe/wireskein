//! A probe reached as a browser reaches it (`browser`): the page's USB stood in for by a TCP connection to
//! oep-client-python's virtual bench, read only inside the client's own waits (no thread brings what comes in, as in
//! a page). Run with the bench's port: python -m oep_client.virtual_bench_serve --tcp 0 --framing length --profile
//! p4-x035, then WIRESKEIN_VIRTUAL_BENCH=127.0.0.1:PORT cargo test -p wireskein-oep --test browser_page
//! (without it nothing is tried here; the built web app against the same bench: web/tools/webusb.mjs).

use std::collections::BTreeMap;
use std::io::{ErrorKind, Read, Write};
use std::net::TcpStream;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use wireskein_capture::{Chan, Ctl, Driver, Mode, Open, Request};
use wireskein_oep::browser::{Inlet, Link, Page, Shape, WebOep, WebProbe};
use wireskein_oep::kept::Keeps;
use wireskein_oep::{Error, Result};

#[derive(Default)]
struct Store(Mutex<BTreeMap<String, String>>, AtomicU32);

impl Keeps for Store {
    fn get(&self, unit: &str) -> Option<String> {
        self.0.lock().unwrap().get(unit).cloned()
    }
    fn set(&self, unit: &str, text: &str) {
        self.1.fetch_add(1, Ordering::SeqCst);
        self.0.lock().unwrap().insert(unit.into(), text.into());
    }
}

struct Bench {
    addr: String,
    unit: String,
    store: Arc<Store>,
    closed: Arc<AtomicU32>,
}

struct Pipe {
    s: Mutex<TcpStream>,
    inlet: Inlet,
    closed: Arc<AtomicU32>,
}

impl Page for Bench {
    fn list(&self) -> Result<Vec<WebProbe>> {
        Ok(vec![WebProbe {
            serial: self.unit.to_ascii_uppercase(),
            product: Some("a virtual bench".into()),
            vid: 0x1209,
            pid: 0x4F45,
        }])
    }
    fn open(&self, serial: &str, inlet: Inlet) -> Result<Box<dyn Link>> {
        assert_eq!(serial, self.unit.to_ascii_uppercase());
        let s = TcpStream::connect(&self.addr).map_err(|e| Error::Io(e.to_string()))?;
        s.set_nodelay(true).unwrap();
        Ok(Box::new(Pipe {
            s: Mutex::new(s),
            inlet,
            closed: self.closed.clone(),
        }))
    }
    fn keeps(&self) -> Option<Arc<dyn Keeps>> {
        Some(self.store.clone())
    }
}

impl Link for Pipe {
    fn send(&self, data: &[u8]) -> Result<()> {
        self.s
            .lock()
            .unwrap()
            .write_all(data)
            .map_err(|e| Error::Io(e.to_string()))
    }
    fn wait(&self, d: Duration) {
        let mut s = self.s.lock().unwrap();
        s.set_read_timeout(Some(d.max(Duration::from_millis(1)))).unwrap();
        let mut b = vec![0; 32 * 1024];
        match s.read(&mut b) {
            Ok(0) => self.inlet.ended("the bench hung up"),
            Ok(n) => {
                b.truncate(n);
                assert!(
                    self.inlet.came(b, 7),
                    "the reader takes all of it before it waits again"
                );
            }
            Err(e) if matches!(e.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut) => {}
            Err(e) => self.inlet.ended(&e.to_string()),
        }
    }
    fn close(&self) {
        self.closed.fetch_add(1, Ordering::SeqCst);
    }
    fn shape(&self) -> Shape {
        Shape {
            packet: 512,
            transfer: 32 * 1024,
            depth: 8,
        }
    }
}

fn bits(c: &Chan) -> Vec<u8> {
    let Chan::Bits { data, n, .. } = c else { panic!("bits") };
    let b = data.bytes().unwrap();
    (0..*n as usize).map(|i| b[i / 8] >> (i % 8) & 1).collect()
}

#[test]
fn a_page_captures_from_a_probe() {
    let Ok(addr) = std::env::var("WIRESKEIN_VIRTUAL_BENCH") else {
        eprintln!("no virtual bench (WIRESKEIN_VIRTUAL_BENCH)");
        return;
    };
    // its unit_id, over TCP as a system asks it
    let unit = {
        let mut d = wireskein_oep::driver::Oep
            .open(&format!("tcp://{addr}"), &Open::new("t"))
            .unwrap();
        let u = d.caps().unwrap().extra["probe"]["unit_id"]
            .as_str()
            .unwrap()
            .to_string();
        d.close().unwrap();
        u
    };
    let (store, closed) = (Arc::new(Store::default()), Arc::new(AtomicU32::new(0)));
    let web = WebOep::new(Arc::new(Bench {
        addr,
        unit: unit.clone(),
        store: store.clone(),
        closed: closed.clone(),
    }));
    let found = web.list().unwrap();
    assert_eq!(found[0].source, format!("oep:oep://{unit}"));
    let at = format!("oep://{unit}");
    let lines =
        |n: usize| -> Vec<(String, String)> { (0..n).map(|k| (format!("L{k}"), format!("GPIO{}", 10 + k))).collect() };

    let mut dev = web.open(&at, &Open::new("a page")).unwrap();
    assert!(dev.caps().unwrap().lines.iter().any(|l| l.id == "GPIO10"));
    // one shot: the bench's waveform, sample i is the counter i
    let got = dev
        .capture(&Request::new(lines(3), 20_000_000, 1000), &Ctl::new())
        .unwrap();
    for (k, c) in got.channels.iter().enumerate() {
        let b = bits(c);
        assert_eq!(b.len(), 1000);
        assert!(b.iter().enumerate().all(|(i, &v)| v as usize == i >> k & 1), "line {k}");
    }
    let link = &got.meta["probe"]["link"];
    assert_eq!(link["reader"], "webusb", "{link}");
    // the session's id is kept while it is open
    assert!(!store.0.lock().unwrap()[&unit].is_empty());

    // a stream, watched and stopped by a press
    let mut req = Request::new(lines(4), 1_000_000, 0);
    req.mode = Mode::Stream;
    req.duration_s = Some(20.0);
    let (heard, watched) = (Arc::new(AtomicU32::new(0)), Arc::new(AtomicU32::new(0)));
    let (h, w) = (heard.clone(), watched.clone());
    let stop = Arc::new(Mutex::new(None::<Ctl>));
    let s2 = stop.clone();
    let ctl = Ctl::new()
        .hearing(move |_| {
            if h.fetch_add(1, Ordering::SeqCst) == 2 {
                s2.lock().unwrap().as_ref().unwrap().stop();
            }
        })
        .watching(move |_| {
            w.fetch_add(1, Ordering::SeqCst);
        });
    *stop.lock().unwrap() = Some(ctl.clone());
    let got = dev.capture(&req, &ctl).unwrap();
    assert!(heard.load(Ordering::SeqCst) >= 3 && watched.load(Ordering::SeqCst) >= 1);
    let parts = got.parts.unwrap();
    assert!(got.lost.is_empty(), "{:?}", got.lost);
    let l0 = bits(&parts[0].channels[0]);
    assert!(l0.len() > 100_000, "{}", l0.len());
    assert!(
        l0.windows(2).all(|w| w[0] != w[1]),
        "the counter's lowest bit turns at each sample"
    );
    if let Some(d) = got.temp_dir {
        let _ = std::fs::remove_dir_all(d);
    }
    dev.close().unwrap();
    assert_eq!(closed.load(Ordering::SeqCst), 1, "the interface is let go");
    assert_eq!(store.0.lock().unwrap()[&unit], "", "no session left open");

    // a probe not given to the page, a way a page does not have
    let e = web.open("oep://000000000000", &Open::new("a page")).err().unwrap();
    assert!(
        e.to_string().contains("not among the probes this page was given"),
        "{e}"
    );
    let e = web.open("tcp://127.0.0.1:1", &Open::new("a page")).err().unwrap();
    assert!(e.to_string().contains("by its USB vendor interface only"), "{e}");
}
