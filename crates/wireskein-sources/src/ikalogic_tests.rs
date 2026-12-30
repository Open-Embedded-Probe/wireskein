//! The driver against a stand-in for ScanaStudio's server, made from the protocol its maker publishes: a clock on CH1,
//! a line that rises at a known sample on CH2, one that never changes on CH3. It says things nobody asked for between
//! its answers, and sends its messages in pieces with a ping among them.

use super::*;
use std::io::{Read, Write};
use std::net::{Ipv4Addr, TcpListener, TcpStream};
use std::sync::{Arc, Mutex};

const RATE: u64 = 25_000_000;
const RISE: i64 = 30_000;

#[derive(Clone)]
struct Stand {
    protocol: u64,
    /// it never triggers
    deaf: bool,
    /// it ends this many samples short
    short: i64,
    refuses: bool,
    booting: bool,
    /// logic levels in steps, not a threshold of any height
    steps: bool,
    /// no external trigger input (else one, its threshold to be set unless it has `steps`)
    no_ext: bool,
    said: Arc<Mutex<Vec<Value>>>,
}

impl Default for Stand {
    fn default() -> Stand {
        Stand {
            protocol: PROTOCOL,
            deaf: false,
            short: 0,
            refuses: false,
            booting: false,
            steps: false,
            no_ext: false,
            said: Arc::default(),
        }
    }
}

fn edges(k: u64, n: i64) -> Vec<(i64, u8)> {
    let all: Vec<(i64, u8)> = match k {
        0 => (0..n).step_by(10).map(|t| (t, (t / 10 % 2) as u8)).collect(),
        1 => vec![(0, 0), (RISE, 1)],
        _ => vec![(0, 1)],
    };
    all.into_iter().filter(|e| e.0 < n).collect()
}

struct Wire(TcpStream);

impl Wire {
    fn frame(&mut self, head: u8, b: &[u8]) {
        let mut f = vec![head];
        match b.len() {
            n @ 0..=125 => f.push(n as u8),
            n @ 126..=0xFFFF => {
                f.push(126);
                f.extend((n as u16).to_be_bytes());
            }
            n => {
                f.push(127);
                f.extend((n as u64).to_be_bytes());
            }
        }
        f.extend(b);
        let _ = self.0.write_all(&f);
    }
    fn say(&mut self, v: Value) {
        let t = v.to_string();
        let (a, b) = t.as_bytes().split_at(t.len() / 2);
        self.frame(1, a);
        self.frame(0x89, b"there?");
        self.frame(0x80, b);
    }
    /// A client's next text (None: it has gone).
    fn hear(&mut self) -> Option<Value> {
        loop {
            let mut h = [0u8; 2];
            self.0.read_exact(&mut h).ok()?;
            assert_eq!(h[1] & 0x80, 0x80, "a client masks what it sends");
            let mut n = (h[1] & 0x7F) as usize;
            if n == 126 {
                let mut l = [0u8; 2];
                self.0.read_exact(&mut l).ok()?;
                n = u16::from_be_bytes(l) as usize;
            }
            let (mut mask, mut b) = ([0u8; 4], vec![0u8; n]);
            self.0.read_exact(&mut mask).ok()?;
            self.0.read_exact(&mut b).ok()?;
            b.iter_mut().zip(mask.iter().cycle()).for_each(|(x, m)| *x ^= m);
            match h[0] {
                0x81 => return Some(serde_json::from_slice(&b).unwrap()),
                0x8A => assert_eq!(b, b"there?"),
                0x88 => return None,
                k => panic!("{k:x}"),
            }
        }
    }
}

impl Stand {
    fn has(&self, kind: &str) -> bool {
        self.said.lock().unwrap().iter().any(|v| v["type"] == kind)
    }

    fn at(&self) -> String {
        let l = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        let at = format!("127.0.0.1:{}", l.local_addr().unwrap().port());
        let me = self.clone();
        std::thread::spawn(move || {
            for s in l.incoming().flatten() {
                let me = me.clone();
                std::thread::spawn(move || me.talk(s));
            }
        });
        at
    }

    fn talk(&self, mut s: TcpStream) {
        let mut head = vec![];
        while !head.ends_with(b"\r\n\r\n") {
            let mut b = [0];
            if s.read_exact(&mut b).is_err() {
                return;
            }
            head.push(b[0]);
        }
        let head = String::from_utf8(head).unwrap();
        assert!(
            head.starts_with("GET / HTTP/1.1\r\n") && head.contains("Upgrade: websocket"),
            "{head}"
        );
        let yes = "HTTP/1.1 101 Switching Protocols\r\nupgrade: websocket\r\nconnection: Upgrade\r\n\
                   sec-websocket-accept: s3pPLMBiTxaQ9kYGzzhZRbK+xOo=\r\n\r\n";
        s.write_all(yes.as_bytes()).unwrap();
        let mut w = Wire(s);
        w.say(
            json!({"type": "server_info", "protocol": self.protocol, "version": "6.0.36", "commit": "0", "date": ""}),
        );
        w.say(json!({"type": "hw_devices", "devices": [], "monitor_active": true, "demo": []}));
        let mut n = 0;
        while let Some(v) = w.hear() {
            self.said.lock().unwrap().push(v.clone());
            let id = v["id"].clone();
            let state = |s: &str, last: i64| json!({"type": "state", "state": s, "last_sample": last, "data_gen": 1});
            match v["type"].as_str().unwrap() {
                "list_devices" => w.say(json!({"type": "hw_devices", "id": id, "monitor_active": true,
                    "devices": [{"serial": "SP259001", "description": "SP259", "model": "sp259", "booting": self.booting}],
                    "demo": ["se254"]})),
                "device_capabilities" => {
                    let mut c = json!({"type": "capabilities", "id": id, "device": v["device"],
                        "sample_rates": [250_000_000, RATE, 1_000_000], "sample_depths": [1000, 4_000_000_000u64],
                        "logic_levels": [], "logic_level_groups": ["CH1 to CH3", "CH4 to CH6"]});
                    c["can_ext_trig_in"] = json!(!self.no_ext);
                    if !self.steps {
                        c["ext_trig_threshold"] = json!({"min": -2.0, "max": 2.5, "step": 0.1f32, "presets": []});
                    }
                    if self.steps {
                        c["logic_levels"] = json!([1.8, 3.3]);
                    } else {
                        c["custom_threshold"] = json!({"min": 0.1f32, "max": 5.0, "step": 0.05f32, "presets": []});
                    }
                    w.say(c);
                }
                "open_workspace" => {
                    let names = ["CH1", "CH 2", "CH3"];
                    let names: Vec<Value> = names.iter().map(|n| json!({"name": n, "color": "", "label": ""})).collect();
                    w.say(json!({"type": "hello", "protocol": 11, "workspace_id": 7, "device_name": "SP259",
                        "sample_rate": 1, "requested_samples": 1, "channels": names, "state": "idle",
                        "last_sample": -1, "data_gen": 0}));
                    w.say(state("idle", -1));
                }
                "close_workspace" => w.say(json!({"type": "workspace_closed", "workspace_id": v["workspace_id"]})),
                "start_capture" if self.refuses => {
                    w.say(state("preparing", -1));
                    w.say(json!({"type": "capture_refused", "reason": "no probe on input 1", "subject": "probe"}));
                    w.say(state("idle", -1));
                }
                "start_capture" => {
                    n = v["samples"].as_i64().unwrap() - self.short;
                    w.say(state("preparing", -1));
                    w.say(json!({"type": "capture_config", "sample_rate": v["sample_rate"]}));
                    w.say(state("waiting_trigger", -1));
                    if !self.deaf {
                        w.say(state("sampling", 10));
                        w.say(json!({"type": "progress", "last_sample": n / 2, "data_gen": 1}));
                        w.say(state("done", n - 1));
                        w.say(json!({"type": "annotations", "measures": [], "markers": [
                            {"id": 1, "label": "M", "sample": 5}, {"id": 2, "label": "T", "sample": 2998, "trigger": true}]}));
                    }
                }
                "stop_capture" => w.say(state("done", 99)),
                "transitions" => {
                    let (from, to) = (v["from"].as_i64().unwrap(), v["to"].as_i64().unwrap());
                    let all = edges(v["channel"].as_u64().unwrap(), n.min(to));
                    let first = all.iter().rposition(|e| e.0 <= from).unwrap();
                    let page: Vec<_> = all[first..].iter().take(v["max"].as_u64().unwrap() as usize).collect();
                    let mut b = [MAGIC, id.as_u64().unwrap() as u32, page.len() as u32]
                        .iter()
                        .flat_map(|x| x.to_le_bytes())
                        .collect::<Vec<u8>>();
                    for (t, l) in page {
                        b.extend(t.to_le_bytes());
                        b.push(*l);
                    }
                    w.say(json!({"type": "progress", "last_sample": n - 1, "data_gen": 1}));
                    w.frame(0x82, &b);
                }
                k => panic!("{k}"),
            }
        }
    }
}

fn req(channels: &[(&str, &str)], samples: u64) -> Request {
    let own = channels.iter().map(|(n, id)| (n.to_string(), id.to_string())).collect();
    Request::new(own, RATE, samples)
}

fn open(at: &str, id: &str) -> Result<Box<dyn Device>> {
    Ikalogic::default().open(&format!("{id}?at={at}"), &Open::new("test"))
}

fn bits(c: &Chan) -> Vec<u8> {
    match c {
        Chan::Bits { data, n, .. } => {
            let b = data.bytes().unwrap();
            (0..*n as usize).map(|k| b[k / 8] >> (k % 8) & 1).collect()
        }
        _ => panic!("no logic line"),
    }
}

#[test]
fn a_capture_is_read_whole_with_its_trigger() {
    let s = Stand::default();
    let mut d = open(&s.at(), "").unwrap();
    assert_eq!(d.facts()["serial"], "SP259001");
    let c = d.caps().unwrap();
    let ids: Vec<&str> = c.lines.iter().map(|l| l.id.as_str()).collect();
    assert_eq!(
        (ids, c.rates),
        (vec!["CH1", "CH2", "CH3"], vec![1_000_000, RATE, 250_000_000])
    );
    assert_eq!(
        c.thresholds,
        Thresholds::Range {
            min: 0.1,
            max: 5.0,
            step: 0.05
        }
    );
    let mut r = req(&[("CLK", "CH1"), ("GO", "CH2"), ("IDLE", "CH3")], 100_000);
    r.trigger = Some(("GO".into(), "rise".into()));
    r.pretrigger = Some(30_000);
    r.threshold_v = Some(1.65);
    let a = d.capture(&r, &Ctl::new()).unwrap();
    assert_eq!((a.tick_hz, a.samples, a.lost.len()), ((RATE, 1), Some(100_000), 0));
    assert_eq!(a.meta["trigger_tick"], RISE);
    let v: Vec<Vec<u8>> = a.channels.iter().map(bits).collect();
    for t in 0..100_000usize {
        let want = [(t / 10 % 2) as u8, (t as i64 >= RISE) as u8, 1];
        assert_eq!([v[0][t], v[1][t], v[2][t]], want, "{t}");
    }
    let said = s.said.lock().unwrap();
    let start = said.iter().find(|v| v["type"] == "start_capture").unwrap();
    assert_eq!(start["logic_levels"], json!([1.65, 1.65]));
    assert_eq!(start["trigger"]["position"], 0.3);
    assert_eq!(
        start["trigger"]["trig_a"],
        json!({"kind": "edge", "channel": 1, "edge": "rising"})
    );
    // (every page of the clock's ten thousand changes)
    assert!(said.iter().filter(|v| v["type"] == "transitions").count() > 5);
    let count = |k: &str| said.iter().filter(|v| v["type"] == k).count();
    assert_eq!(count("open_workspace"), count("close_workspace"));
}

#[test]
fn a_trigger_on_its_external_input() {
    let take = |s: &Stand, volts: Option<f64>| {
        let mut r = req(&[("A", "CH1")], 10_000);
        r.trigger = Some(("EXT".into(), "fall".into()));
        r.trigger_volts = volts;
        r.pretrigger = Some(3000);
        let mut d = open(&s.at(), "").unwrap();
        (d.caps().unwrap().external, d.capture(&r, &Ctl::new()))
    };
    let start = |s: &Stand| {
        let said = s.said.lock().unwrap();
        said.iter().find(|v| v["type"] == "start_capture").unwrap().clone()
    };
    let s = Stand::default();
    let (ext, got) = take(&s, Some(1.5));
    assert_eq!(
        ext,
        Some(External {
            volts: Some((-2.0, 2.5))
        })
    );
    // (where the server marks it)
    assert_eq!(got.unwrap().meta["trigger_tick"], 2998);
    let said = start(&s);
    assert_eq!(said["ext_trig_threshold"], 1.5);
    assert_eq!(said["trigger"]["position"], 0.3);
    assert_eq!(
        said["trigger"]["trig_a"],
        json!({"kind": "ext", "edge": "falling", "impedance": "100k"})
    );
    let why = take(&s, Some(3.0)).1.unwrap_err().to_string();
    assert!(why.contains("takes -2 to 2.5 V"), "{why}");
    // a level of its own
    let s = Stand {
        steps: true,
        ..Stand::default()
    };
    let (ext, got) = take(&s, None);
    assert_eq!(ext, Some(External { volts: None }));
    got.unwrap();
    assert!(start(&s).get("ext_trig_threshold").is_none());
    let s = Stand {
        no_ext: true,
        ..Stand::default()
    };
    let (ext, got) = take(&s, None);
    assert_eq!(ext, None);
    assert!(got.unwrap_err().to_string().contains("no external trigger input"));
}

#[test]
fn what_goes_wrong_is_said() {
    let one = |s: &Stand, set: &dyn Fn(&mut Request)| {
        let mut r = req(&[("A", "CH1")], 10_000);
        r.timeout_s = 0.2;
        set(&mut r);
        open(&s.at(), "").unwrap().capture(&r, &Ctl::new())
    };
    let trigger = |r: &mut Request| r.trigger = Some(("A".into(), "fall".into()));
    let deaf = Stand {
        deaf: true,
        ..Stand::default()
    };
    let e = one(&deaf, &trigger).unwrap_err();
    assert!(e.to_string().contains("no trigger came"), "{e}");
    assert!(deaf.has("stop_capture") && deaf.has("close_workspace"));
    let e = one(
        &Stand {
            refuses: true,
            ..Stand::default()
        },
        &|_| {},
    );
    assert!(e.unwrap_err().to_string().contains("no probe on input 1"));
    let a = one(
        &Stand {
            short: 500,
            ..Stand::default()
        },
        &|_| {},
    )
    .unwrap();
    assert_eq!((a.samples, a.lost.len()), (Some(9_500), 1));
    assert!(a.lost[0].reason.contains("9500 of the 10000"), "{}", a.lost[0].reason);
    let e = one(
        &Stand {
            booting: true,
            ..Stand::default()
        },
        &|_| {},
    );
    assert!(e.unwrap_err().to_string().contains("still starting"));
    let e = one(&Stand::default(), &|r| {
        trigger(r);
        r.pretrigger = Some(9_500);
    });
    assert!(e.unwrap_err().to_string().contains("nine tenths"));
}

#[test]
fn a_server_is_known_by_what_it_says() {
    let old = Stand {
        protocol: 10,
        ..Stand::default()
    };
    let e = open(&old.at(), "").err().unwrap().to_string();
    assert!(e.contains("speaks version 10") && e.contains("update"), "{e}");
    // no server there, and one that is something else
    let gone = {
        let l = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        l.local_addr().unwrap().port()
    };
    let e = open(&format!("127.0.0.1:{gone}"), "").err().unwrap().to_string();
    assert!(e.contains("start ScanaStudio 6"), "{e}");
    let l = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
    let web = l.local_addr().unwrap().port();
    std::thread::spawn(move || {
        for mut s in l.incoming().flatten() {
            let _ = s.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 0\r\n\r\n");
            let _ = s.read(&mut [0; 512]);
        }
    });
    let e = open(&format!("127.0.0.1:{web}"), "").err().unwrap().to_string();
    assert!(e.contains("no WebSocket server"), "{e}");
}

#[test]
fn a_device_is_found_by_its_serial_and_a_demo_by_its_name() {
    let s = Stand {
        steps: true,
        ..Stand::default()
    };
    let at = s.at();
    let of = Ikalogic { at: Some(at.clone()) };
    let list = of.list().unwrap();
    assert_eq!(list.len(), 1);
    assert_eq!(list[0].source, format!("ikalogic:SP259001?at={at}"));
    assert_eq!(list[0].label, "Ikalogic SP259 [SP259001]");
    let mut d = open(&at, "se254").unwrap();
    assert_eq!(d.facts()["model"], "SE254 (demo)");
    assert_eq!(d.caps().unwrap().thresholds, Thresholds::Steps(vec![0.9, 1.65]));
    let mut r = req(&[("A", "CH3")], 1000);
    r.threshold_v = Some(1.65);
    d.capture(&r, &Ctl::new()).unwrap();
    let said = s.said.lock().unwrap();
    let start = said.iter().find(|v| v["type"] == "start_capture").unwrap();
    assert_eq!(start["logic_levels"], json!([3.3, 3.3]));
    drop(said);
    let e = open(&at, "NOPE").err().unwrap().to_string();
    assert!(e.contains("it sees SP259001"), "{e}");
    for bad in ["x?port=1", "?at=", "?at=h:0", "?at=:1"] {
        assert!(parse_address(bad).is_err(), "{bad}");
    }
    assert_eq!(place("[::1]:5").unwrap(), ("::1".into(), 5));
    assert_eq!(place("bench.local").unwrap(), ("bench.local".into(), PORT));
}

/// A stand-in kept up for a while, its address said.
#[test]
#[ignore = "a server to try the programs against, for two minutes"]
fn a_scanastudio_to_try() {
    println!("ikalogic:?at={}", Stand::default().at());
    std::thread::sleep(Duration::from_secs(120));
}
