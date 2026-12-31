//! WireSkein's core in plain Rust: a capture's lines (their changes) to claims in the analysis format
//! (docs/analysis-format.md), with no Python in it, to be shared by a native app, the web (WASM) and Python
//! (`wireskein-py`).
//!
//! Built up beside the Python engine a part at a time (bench/notes/2026-11-24-rust-plan.ja.md): each part is judged on
//! the bench against the Python one (equal or better, not the same), and only then made the product's default.

mod ads1115;
pub mod caliper;
pub mod can;
pub mod cec;
pub mod cjtag;
pub mod claim;
pub mod clocked;
pub mod copies;
pub mod dali;
pub mod dcc;
pub mod declared;
pub mod devices;
pub mod dht;
mod display;
pub mod duplex;
mod eeprom;
pub mod features;
pub mod flash;
mod glcd;
pub mod halved;
pub mod hub75;
pub mod hx711;
pub mod i2c;
mod i2cframes;
mod i2chub;
pub mod i2cin;
mod i2cmore;
mod i2cparts;
mod i2csmbus;
pub mod i2s;
pub mod i3c;
pub mod irnec;
pub mod j1850;
pub mod joybus;
pub mod jtag;
pub mod kernels;
pub mod latch;
pub mod lcd;
pub mod lcd8080;
pub mod lcdbus;
mod max7219;
pub mod mdio;
pub mod microwire;
pub mod modules;
mod modules_links;
mod modules_more;
pub mod named;
pub mod obd;
mod oled;
pub mod onewire;
pub mod parallel;
pub mod pdm;
pub mod ps2;
pub mod pulse;
pub mod pulsecode;
mod pulsed;
pub mod pwmcode;
mod rc;
pub mod rebuild;
pub mod rgbled;
pub mod riscv_dm;
pub mod rvswd;
pub mod sampled;
mod scout;
pub mod sdmmc;
pub mod sdspi;
pub mod sent;
pub mod serial;
mod shiftin;
pub mod sht1x;
pub mod slowat;
pub mod spdif;
pub mod spi;
mod spichips;
mod spiextra;
mod spiframes;
mod spimore;
mod spimotor;
mod spiparts;
pub mod ssi;
pub mod swd;
pub mod swim;
pub mod swio;
pub mod sync;
pub mod syncunk;
pub mod textup;
pub mod tm1637;
pub mod uart;
mod uartrates;
pub mod upper;
pub mod usb;
pub mod usbpd;
pub mod view;
pub mod wiegand;

pub use claim::Claim;
pub use view::{Channel, View};

/// A reading of some lines that may become a claim: its score, and the best other reading of the same lines by the
/// same reader that is no same reading (another idle level, another rate), if any.
#[derive(Debug, Clone)]
pub struct Candidate {
    pub protocol: String,
    pub roles: std::collections::BTreeMap<String, String>,
    pub score: f64,
    pub alt: Option<f64>,
    pub params: serde_json::Map<String, serde_json::Value>,
    pub evidence: serde_json::Map<String, serde_json::Value>,
    pub layers: Box<serde_json::value::RawValue>,
}

pub const CLAIM_COST: f64 = 0.3;
/// An I2C read this well is no SPI with a select.
const I2C_SURE: f64 = 0.9;

fn lines(c: &Candidate) -> std::collections::BTreeSet<&str> {
    c.roles.values().map(|s| s.as_str()).collect()
}

/// The set of candidates using each line once with the most value, by branch and bound over the candidates best
/// first (Python's `stack.explanations`); `order`: the candidates by value, best first. Past a bound on the search,
/// the best set found so far (the greedy one is the first found).
fn pack(cands: &[Candidate], order: &[usize], vals: &[f64]) -> Vec<usize> {
    const STEPS: usize = 200_000;
    let sets: Vec<std::collections::BTreeSet<&str>> = order.iter().map(|&i| lines(&cands[i])).collect();
    let mut rest = vec![0.0; order.len() + 1];
    for k in (0..order.len()).rev() {
        rest[k] = rest[k + 1] + vals[k];
    }
    struct Search<'a> {
        sets: Vec<std::collections::BTreeSet<&'a str>>,
        vals: Vec<f64>,
        rest: Vec<f64>,
        best: f64,
        best_set: Vec<usize>,
        cur: Vec<usize>,
        used: std::collections::BTreeMap<&'a str, usize>,
        steps: usize,
    }
    impl Search<'_> {
        fn go(&mut self, k: usize, v: f64) {
            self.steps += 1;
            if v > self.best + 1e-12 {
                self.best = v;
                self.best_set = self.cur.clone();
            }
            if k == self.sets.len() || v + self.rest[k] <= self.best + 1e-12 || self.steps > STEPS {
                return;
            }
            if self.sets[k].iter().all(|l| !self.used.contains_key(l)) {
                self.cur.push(k);
                for l in self.sets[k].clone() {
                    self.used.insert(l, k);
                }
                self.go(k + 1, v + self.vals[k]);
                for l in self.sets[k].clone() {
                    self.used.remove(l);
                }
                self.cur.pop();
            }
            self.go(k + 1, v);
        }
    }
    let mut s = Search {
        sets,
        vals: vals.to_vec(),
        rest,
        best: 0.0,
        best_set: vec![],
        cur: vec![],
        used: Default::default(),
        steps: 0,
    };
    s.go(0, 0.0);
    s.best_set.into_iter().map(|k| order[k]).collect()
}

/// The claims among the candidates: the set using each line once with the most value (the lines a reading explains
/// times its score past the claim's cost; `pack`); each claim's margin over the best rival (another reading on some of its
/// lines, not the same protocol on fewer of them), its verdict from the two.
pub fn choose(mut cands: Vec<Candidate>) -> Vec<Claim> {
    // (a reading only - its evidence `reading_only`: one whose lines hold no framing of their own, read where a
    // caller names them, a test's or a spec's pins, never put up as a claim)
    cands.retain(|c| c.score > CLAIM_COST && c.evidence.get("reading_only") != Some(&serde_json::Value::Bool(true)));
    // an SPI of the two lines that an I2C reads surely, alone or with a third as its select, is no rival of it: its
    // STARTs and STOPs change the data while the clock is high, as no SPI does, and a line that marks the exchange (a
    // trigger's) is around its clocks whatever they are, eight at a time once in eight (an SHT21's, of sigrok-dumps)
    // (either of the two taken for the clock)
    let on = |c: &Candidate, a: &str, b: &str| {
        let mut of = [c.roles.get(a).cloned(), c.roles.get(b).cloned()];
        of.sort();
        of
    };
    let sure: Vec<_> = (cands.iter())
        .filter(|c| c.protocol == "i2c" && c.score >= I2C_SURE)
        .map(|c| on(c, "scl", "sda"))
        .collect();
    cands.retain(|c| {
        let one = c.protocol == "spi" && c.roles.len() == 2 + usize::from(c.roles.contains_key("cs"));
        !(one && sure.contains(&on(c, "clk", "data0")))
    });
    let value = |c: &Candidate| c.roles.len() as f64 * (c.score - CLAIM_COST);
    let mut order: Vec<usize> = (0..cands.len()).collect();
    order.sort_by(|&a, &b| value(&cands[b]).partial_cmp(&value(&cands[a])).unwrap().then(a.cmp(&b)));
    let vals: Vec<f64> = order.iter().map(|&i| value(&cands[i])).collect();
    let chosen = pack(&cands, &order, &vals);
    let mut out = vec![];
    for &i in &chosen {
        let c = &cands[i];
        let ls = lines(c);
        // the margin: the best set without this reading (nor a less complete one of its protocol on its lines), the
        // value lost over the lines whose reading changes; its own alternative (another idle level, another rate)
        // a rival too, as one line read otherwise
        let keep: Vec<usize> = order
            .iter()
            .copied()
            .filter(|&j| j != i && !(cands[j].protocol == c.protocol && lines(&cands[j]).is_subset(&ls)))
            .collect();
        let kv: Vec<f64> = keep.iter().map(|&j| value(&cands[j])).collect();
        let alt = pack(&cands, &keep, &kv);
        let total = |set: &[usize]| set.iter().map(|&j| value(&cands[j])).sum::<f64>();
        let owner = |set: &[usize]| -> std::collections::BTreeMap<String, usize> {
            set.iter()
                .flat_map(|&j| cands[j].roles.values().map(move |l| (l.clone(), j)))
                .collect()
        };
        let (ob, oa) = (owner(&chosen), owner(&alt));
        let changed = ob
            .keys()
            .chain(oa.keys())
            .collect::<std::collections::BTreeSet<_>>()
            .into_iter()
            .filter(|l| ob.get(*l) != oa.get(*l))
            .count();
        let mut margin = (total(&chosen) - total(&alt)) / changed.max(1) as f64;
        let mut rival = alt.iter().any(|&j| !lines(&cands[j]).is_disjoint(&ls));
        if let Some(a) = c.alt {
            margin = margin.min(c.score - a.max(CLAIM_COST));
            rival = true;
        }
        // (unknown-sync: a kind of its own, never a known protocol's verdict)
        let verdict = if c.protocol == "sync_unknown" {
            "unknown-sync"
        } else {
            verdict(c.score, margin, rival)
        };
        // a bus of several targets (an SPI with a select per device) comes out as its targets' claims, each its own
        // reading under the bus's verdict
        if c.params.contains_key("targets")
            && let Ok(v) = serde_json::from_str::<serde_json::Value>(c.layers.get())
            && let Some(ts) = v["targets"].as_array()
        {
            for t in ts {
                out.push(Claim {
                    protocol: c.protocol.clone(),
                    roles: serde_json::from_value(t["roles"].clone()).unwrap_or_default(),
                    verdict: verdict.into(),
                    score: (t["score"].as_f64().unwrap_or(c.score) * 1e4).round() / 1e4,
                    margin: (margin * 1e4).round() / 1e4,
                    params: t["params"].as_object().cloned().unwrap_or_default(),
                    evidence: t["evidence"].as_object().cloned().unwrap_or_default(),
                    layers: claim::raw(serde_json::to_string(&t["layers"]).unwrap()),
                    total: t["score"].as_f64().unwrap_or(c.score),
                    rival,
                    bus: c.params.get("bus").and_then(|b| b.as_str()).map(String::from),
                });
            }
            continue;
        }
        out.push(Claim {
            protocol: c.protocol.clone(),
            roles: c.roles.clone(),
            verdict: verdict.into(),
            score: (c.score * 1e4).round() / 1e4,
            margin: (margin * 1e4).round() / 1e4,
            params: c.params.clone(),
            evidence: c.evidence.clone(),
            layers: c.layers.clone(),
            total: c.score,
            rival,
            bus: None,
        });
    }
    out
}

/// The verdict at a score and margin, by the engine's rule (over a rival reading, lower bars).
pub fn verdict(score: f64, margin: f64, rival: bool) -> &'static str {
    let confirmed = (score >= 0.85 && margin >= 0.15)
        || (rival && ((score >= 0.80 && margin >= 0.25) || (score >= 0.60 && margin >= 0.50)));
    if confirmed {
        "confirmed"
    } else if score >= 0.6 && margin >= 0.05 {
        "likely"
    } else {
        "ambiguous"
    }
}

pub const GENERIC: [&str; 3] = ["uart", "i2c", "spi"]; // readers of any lines' bits, of no framing of their own
pub const SPECIFIC: f64 = 0.6; // a reading of fixed framing this sure stands for a generic one of the same lines

/// Every reading of a part's lines, before the claims are chosen. A generic reading (UART, I2C, SPI) of lines a
/// reading of fixed framing explains is left out where that one is sure: an SPI reading of MDC and MDIO (whose
/// 64-bit frames are whole bytes as well) is MDIO's frames told without their preamble and start, an SPI reading of
/// JTAG's, SD's or I2S's lines (on their clock) their scans, commands or slots told as bytes, an I2C or UART reading
/// of a USB pair its packets' changes.
pub fn candidates(view: &View) -> Vec<Candidate> {
    candidates_with(view, &Default::default())
}

/// Every reading, UART lines in `bauds` read at the baud given.
pub fn candidates_with(view: &View, bauds: &std::collections::BTreeMap<String, f64>) -> Vec<Candidate> {
    let mut h = Hints::default();
    for (p, &b) in bauds {
        h.pins.insert(
            p.clone(),
            PinHint {
                baud: Some(b),
                ..Default::default()
            },
        );
    }
    candidates_of(view, &h)
}

/// The protocols whose readings stand alone: no other reading leaves them out.
const ALONE: [&str; 36] = [
    "mdio",
    "jtag",
    "sdmmc",
    "i2s",
    "usb",
    "cec",
    "dali",
    "dcc",
    "j1850",
    "sent",
    "spdif",
    "swim",
    "usb_pd",
    "wiegand",
    "onewire",
    "ir_nec",
    "dht",
    "rvswd",
    "swio",
    "rgb_led",
    "ps2",
    "swd",
    "can",
    "hx711",
    "dshot",
    "ook",
    "hd44780",
    "lcd8080",
    "parallel",
    "microwire",
    "caliper",
    "sht1x",
    "joybus",
    "hub75",
    "ssi",
    "i3c",
];

/// The generic readers' protocols, but the unknown framing's.
const GENERIC_READ: [&str; 5] = ["uart", "lin", "dmx512", "i2c", "spi"];

/// The readings of the protocols the hints name (none: all), by their readers alone: a decode spec of one RVSWD bus
/// reads no UART on its two million changes. An unknown framing, or a protocol of a table, is read beside every other.
/// The lines are read under the settings the hints give them (a UART's baud and character, an SPI's mode, I2C's SCL
/// rate), the I2C buses they name (`Hints::i2c_named`) whether or not SDA keeps to SCL. A reading the hints refuse
/// (a protocol not asked for, a line named for another, a reading refused, a setting it does not keep to) takes
/// no line from another.
pub fn candidates_of(view: &View, h: &Hints) -> Vec<Candidate> {
    let only = &h.protocols;
    let every = only.is_empty()
        || only
            .iter()
            .any(|p| !ALONE.contains(&p.as_str()) && !GENERIC_READ.contains(&p.as_str()));
    let want = |p: &str| every || only.contains(p);
    let mut cands = vec![];
    if ["uart", "lin", "dmx512"].iter().any(|p| want(p)) {
        cands.extend(uart::candidates_with(view, &h.uart_given()));
    }
    // (an SPI's display is none on an I2C's clock)
    if want("i2c") || want("spi") {
        cands.extend(i2c::candidates_named(
            view,
            &h.i2c_named,
            &h.i2c_freq(),
            &h.i2c_ten_bit_lines(),
        ));
    }
    // (an I2C's transactions are clocked in nines as well: no display's on its clock, but where the hints say so)
    let given = h.spi_given();
    let mut spis = if want("spi") {
        spi::candidates_given(view, &given)
    } else {
        vec![]
    };
    spis.retain(|c| {
        let clk = c.roles.get("clk");
        !c.params.contains_key("dc")
            || clk.and_then(|l| given.get(l)).is_some_and(|g| g.word_bits.is_some())
            || !cands
                .iter()
                .any(|i| i.protocol == "i2c" && i.score >= SPECIFIC && i.roles.get("scl") == clk)
    });
    shiftin::settle(view, &mut spis);
    cands.extend(spis);
    let groups = match ["jtag", "sdmmc", "i2s"].iter().any(|p| want(p)) {
        true => clocked::groups(view),
        false => vec![],
    };
    type Readers<'a> = Vec<(&'a str, &'a dyn Fn() -> Vec<Candidate>)>;
    let read = |readers: Readers| -> Vec<Candidate> {
        let asked = readers.iter().filter(|(p, _)| want(p));
        asked.flat_map(|(_, read)| read()).collect()
    };
    let mut specific = read(vec![
        ("mdio", &|| mdio::candidates(view)),
        ("jtag", &|| jtag::candidates_of(&groups)),
        ("jtag", &|| cjtag::candidates(view)),
        ("sdmmc", &|| sdmmc::candidates_of(&groups, view)),
        ("i2s", &|| i2s::candidates_of(&groups, view)),
        ("usb", &|| usb::candidates(view)),
    ]);
    specific.retain(|c| h.allows(c));
    let sure: Vec<(Option<&str>, std::collections::BTreeSet<&str>)> = specific
        .iter()
        .filter(|c| c.score >= SPECIFIC)
        .map(|c| {
            let clock = ["mdc", "tck", "tckc", "clk", "sck"]
                .iter()
                .find_map(|r| c.roles.get(*r).map(|s| s.as_str()));
            (clock, lines(c))
        })
        .collect();
    // (an SPI read as a serial flash's commands has a framing of its own: no reading of any lines' bits)
    let generic = |c: &Candidate| GENERIC.contains(&c.protocol.as_str()) && !flash::read_so(c);
    cands.retain(|c| {
        !generic(c)
            || !sure.iter().any(|(clock, ls)| {
                lines(c).is_subset(ls) && (c.protocol != "spi" || c.roles.get("clk").map(|s| s.as_str()) == *clock)
            })
    });
    cands.extend(specific);
    // the readers of a line's own timing, each reading checked (CRC, parity, fixed framing, presence pulses, inverse
    // bytes; not an LED string's, whose bits carry no check): a line one of them reads
    // surely carries that protocol, and a generic reading using it (a UART of its pulses, an I2C or SPI taking it as
    // data beside some clock) is left out, as SPI on MDIO's lines above
    let mut own = read(vec![
        ("cec", &|| cec::candidates(view)),
        ("dali", &|| dali::candidates(view)),
        ("dcc", &|| dcc::candidates(view)),
        ("j1850", &|| j1850::candidates(view)),
        ("sent", &|| sent::candidates(view)),
        ("spdif", &|| spdif::candidates(view)),
        ("swim", &|| swim::candidates(view)),
        ("usb_pd", &|| usbpd::candidates(view)),
        ("wiegand", &|| wiegand::candidates(view)),
        ("onewire", &|| onewire::candidates(view)),
        ("ir_nec", &|| irnec::candidates(view)),
        ("dht", &|| dht::candidates(view)),
        ("rvswd", &|| rvswd::candidates(view)),
        ("swio", &|| swio::candidates(view)),
        ("hx711", &|| hx711::candidates(view, h)),
        ("microwire", &|| microwire::candidates(view)),
        ("caliper", &|| caliper::candidates(view)),
        ("joybus", &|| joybus::candidates(view)),
        ("ssi", &|| ssi::candidates(view)),
        ("i3c", &|| i3c::candidates(view)),
        ("sht1x", &|| sht1x::candidates(view)),
        ("dshot", &|| pwmcode::dshot(view)),
        ("ook", &|| pwmcode::ook(view)),
    ]);
    let wide = read(vec![
        ("hub75", &|| hub75::candidates(view)),
        ("hd44780", &|| lcdbus::candidates(view, h)),
        ("lcd8080", &|| lcd8080::candidates(view, h)),
    ]);
    // (a clock that is one of these buses' strobe is no parallel bus's)
    let strobe = |c: &Candidate| ["wr", "e", "clk"].iter().find_map(|r| c.roles.get(*r)).cloned();
    let strobes: Vec<String> = wide.iter().filter_map(strobe).collect();
    own.extend(wide);
    own.extend(read(vec![
        ("parallel", &|| parallel::candidates(view, h, &strobes)),
        ("can", &|| can::candidates_given(view, &h.can_bitrates())),
    ]));
    own.retain(|c| h.allows(c));
    let taken: std::collections::BTreeSet<String> = own
        .iter()
        .filter(|c| c.score >= SPECIFIC)
        .flat_map(|c| c.roles.values().cloned())
        .collect();
    cands.retain(|c| !(generic(c) && c.roles.values().any(|l| taken.contains(l))));
    cands.extend(own);
    cands.extend(read(vec![
        ("rgb_led", &|| rgbled::candidates(view)),
        ("ps2", &|| ps2::candidates(view)),
        ("swd", &|| swd::candidates(view)),
    ]));
    if !every {
        let given = fixed(view, h, &cands);
        cands.extend(given);
        return cands;
    }
    // (an unknown framing has no check of its own: not on a clock put on a grid, which any clock fits - the known
    // framings' checks tell there whether the grid was the clock's)
    let plain: Vec<clocked::Group> = groups.into_iter().filter(|g| g.how != spi::GRIDDED).collect();
    // (an SPI reading's rival where it explains a part of its bus: as an unknown reading, none where another known
    // reading - not the SPI of a part of these lines it rivals - explains its lines better)
    let partial: Vec<Candidate> = spi::partial(view, &cands)
        .into_iter()
        .filter(|u| {
            let ls = lines(u);
            let others: Vec<Candidate> = cands
                .iter()
                .filter(|k| !(k.protocol == "spi" && lines(k).is_subset(&ls)))
                .cloned()
                .collect();
            !unknown(&others, vec![u.clone()]).is_empty()
        })
        .collect();
    cands.extend(partial);
    cands.extend(unknown(&cands, syncunk::candidates_of(&plain)));
    let given = fixed(view, h, &cands);
    cands.extend(given);
    cands
}

/// The JTAGs the hints give whole, as `fixed`.
fn jtag_given(view: &View, h: &Hints, cands: &[Candidate]) -> Vec<Candidate> {
    let mut out = vec![];
    for s in h.buses.iter().filter(|s| s.protocol == "jtag") {
        let of = |r: &str| s.roles.get(r).map(|l| l.as_str());
        let (Some(tck), Some(tms)) = (of("tck"), of("tms")) else {
            continue;
        };
        if cands.iter().any(|c| c.protocol == "jtag" && c.roles == s.roles) {
            continue;
        }
        if let Some(mut c) = jtag::fixed(view, tck, tms, of("tdi"), of("tdo")) {
            c.evidence.insert("reading_only".into(), true.into());
            out.push(c);
        }
    }
    out
}

/// The 1-Wire, the DALI, the DCC, the SENT and the PS/2 the hints give, their first reset, frame, packet, message or
/// byte enough, as `fixed`.
fn one_given(view: &View, h: &Hints, cands: &[Candidate]) -> Vec<Candidate> {
    let mut out = vec![];
    for s in &h.buses {
        let of = |r: &str| s.roles.get(r).and_then(|l| view.channel(l));
        let read = match s.protocol.as_str() {
            _ if cands.iter().any(|c| c.protocol == s.protocol && c.roles == s.roles) => None,
            "onewire" => of("dq").and_then(|c| onewire::fixed(view, c)),
            "dali" => of("dali").and_then(|c| dali::fixed(view, c)),
            "dcc" => of("track").and_then(|c| dcc::fixed(view, c)),
            "sent" => of("data").and_then(|c| sent::fixed(view, c)),
            "ps2" => (of("clk").zip(of("data"))).and_then(|(c, d)| ps2::fixed(view, c, d)),
            _ => None,
        };
        if let Some(mut c) = read {
            c.score = 0.0;
            c.evidence.insert("reading_only".into(), true.into());
            out.push(c);
        }
    }
    out
}

/// The buses the hints give whole - a UART line's baud, and its character (`uart::fixed`), an SPI bus's lines, and mode or
/// not (`spi::fixed`) - read under those settings however little their lines tell, where no reading of the lines' own
/// evidence came of them: a lone character, a stream's first word, as a decode with the user's settings or a trigger
/// on a decoded value reads it. Readings only, never claims.
fn fixed(view: &View, h: &Hints, cands: &[Candidate]) -> Vec<Candidate> {
    let has = |p: &str, ls: &std::collections::BTreeSet<&str>| cands.iter().any(|c| c.protocol == p && lines(c) == *ls);
    let mut out = vec![];
    for (line, g) in h.uart_given() {
        if has("uart", &[line.as_str()].into()) {
            continue;
        }
        if let Some(ch) = view.channel(&line)
            && let Some(c) = uart::fixed(view, ch, &g)
        {
            out.push(c);
        }
    }
    out.extend(jtag_given(view, h, cands));
    out.extend(one_given(view, h, cands));
    let spi = h.spi_given();
    for s in h.buses.iter().filter(|s| s.protocol == "spi") {
        let Some(clk) = s.roles.get("clk") else { continue };
        let g = spi.get(clk).copied().unwrap_or_default();
        let mut data: Vec<(&String, &str)> = s
            .roles
            .iter()
            .filter(|(r, _)| spi::is_data_role(r))
            .map(|(r, l)| (r, l.as_str()))
            .collect();
        // (MOSI before MISO, then data0, data1...)
        data.sort_by_key(|(r, _)| (!r.starts_with('m'), r.starts_with("mi"), r.to_string()));
        let data: Vec<&str> = data.into_iter().map(|(_, l)| l).collect();
        let cs = s.roles.get("cs").map(|c| c.as_str());
        let all: std::collections::BTreeSet<&str> = s.roles.values().map(|l| l.as_str()).collect();
        if has("spi", &all) {
            continue;
        }
        if let Some(c) = spi::fixed(view, clk, cs, &data, g) {
            out.push(c);
        }
    }
    out
}

pub const UNKNOWN_KNOWN_MIN: f64 = 0.5; // a known reading this sure on an unknown reading's clock and lines ...

/// The unknown clocked readings that explain what no known reading explains better (Python's `roots_pack`): none
/// sharing a line with a known reading that scores as much (a free clock "sampling" a known bus's lines must not
/// win by their count), none whose clock and lines hold a sure known reading (its frames that bus's, with their
/// structure).
fn unknown(known: &[Candidate], unk: Vec<Candidate>) -> Vec<Candidate> {
    let clock_of = |c: &Candidate| -> Option<String> {
        ["clk", "scl", "mdc", "tck", "tckc", "sck", "swclk"]
            .iter()
            .find_map(|r| c.roles.get(*r).cloned())
            .or_else(|| c.roles.values().next().cloned())
    };
    unk.into_iter()
        .filter(|u| {
            let ls = lines(u);
            !known.iter().any(|k| {
                let kl = lines(k);
                (k.score >= u.score && !kl.is_disjoint(&ls))
                    || (k.score >= UNKNOWN_KNOWN_MIN && clock_of(k) == u.roles.get("clk").cloned() && kl.is_subset(&ls))
            })
        })
        .collect()
}

/// What the analysis is told (Python's `staged._hinted`): the protocols to read (none: all), each pin's protocol,
/// role and baud, the pins left out, the readings refused and the lines that are one bus.
#[derive(Debug, Default, Clone)]
pub struct Hints {
    pub protocols: std::collections::BTreeSet<String>,
    pub pins: std::collections::BTreeMap<String, PinHint>,
    pub exclude: std::collections::BTreeSet<String>,
    /// readings refused (`reject`: [{"protocol", "lines": [...]}], a GUI's "not this"): a reading of that protocol on
    /// exactly those lines is not tried
    pub reject: Vec<(String, std::collections::BTreeSet<String>)>,
    /// lines that are one bus (`groups`: [[...]]): a reading takes all its lines from inside a group or none
    pub groups: Vec<std::collections::BTreeSet<String>>,
    /// The (SCL, SDA) pairs named as I2C buses (a decode spec's, or a pin hint's one SCL and SDA): read whether or
    /// not SDA keeps to SCL as data (Python's `staged._hinted_groups`)
    pub i2c_named: Vec<(String, String)>,
    /// The settings given a protocol on some lines (Python's `staged._settings`): each named bus's `params`, each pin
    /// hint's keys besides its protocol and role; they narrow the readings of that protocol on those lines
    pub settings: Vec<Setting>,
    /// The buses the hints name (`buses`: each one's protocol and roles, its `params` as given, maybe none)
    pub buses: Vec<Setting>,
    /// The views an SPI's clock is read in, by the clock (`spi::Given::views`): not a caller's hint, `scout`'s
    pub spi_views: std::collections::BTreeMap<String, u8>,
}

/// A protocol's settings on some lines (role → line), as the hints give them.
#[derive(Debug, Default, Clone)]
pub struct Setting {
    pub protocol: String,
    pub roles: std::collections::BTreeMap<String, String>,
    pub params: serde_json::Map<String, serde_json::Value>,
}

/// The sampling edge a hint's SPI settings give (Python's `staged.spi_edge`): `sample_edge`, else `mode` (0-3),
/// else `cpol` and `cpha`; the leading edge where CPHA is 0 (rise for mode 0 and 3).
pub fn spi_edge(p: &serde_json::Map<String, serde_json::Value>) -> Option<&'static str> {
    match p.get("sample_edge").and_then(|v| v.as_str()) {
        Some("rise") => return Some("rise"),
        Some("fall") => return Some("fall"),
        _ => {}
    }
    let int = |k: &str| p.get(k).and_then(|v| v.as_f64()).map(|x| x as i64);
    let (cpol, cpha) = if let Some(m) = int("mode") {
        ((m >> 1) & 1, m & 1)
    } else {
        (int("cpol")?, int("cpha")?)
    };
    Some(if cpol == cpha { "rise" } else { "fall" })
}

/// The select's active level a hint's SPI settings give (`cs_active`: 0 or 1).
pub fn spi_cs_active(p: &serde_json::Map<String, serde_json::Value>) -> Option<u8> {
    p.get("cs_active")
        .and_then(|v| v.as_f64())
        .filter(|&a| a == 0.0 || a == 1.0)
        .map(|a| a as u8)
}

pub const SPI_WORD_BITS: (usize, usize) = (2, 64); // the bits of an SPI's word a hint may give

/// The bits of a word a hint's SPI settings give (`word_bits`: a whole number, 2 to 64).
pub fn spi_word_bits(p: &serde_json::Map<String, serde_json::Value>) -> Option<usize> {
    let w = p.get("word_bits").and_then(|v| v.as_f64())?;
    (w.fract() == 0.0 && (SPI_WORD_BITS.0 as f64..=SPI_WORD_BITS.1 as f64).contains(&w)).then_some(w as usize)
}

pub const SETTING_RATE_TOL: f64 = 0.03; // a reading's rate (a UART's baud, CAN's bitrate) this near the one given

#[derive(Debug, Default, Clone)]
pub struct PinHint {
    pub protocol: Option<String>,
    pub role: Option<String>,
    pub baud: Option<f64>,
}

impl Hints {
    /// Whether nothing is hinted that a reading would be narrowed by.
    fn none(&self) -> bool {
        self.protocols.is_empty()
            && self.pins.is_empty()
            && self.exclude.is_empty()
            && self.settings.is_empty()
            && self.buses.is_empty()
            && self.reject.is_empty()
            && self.groups.is_empty()
    }

    pub fn from_json(v: &serde_json::Value) -> Hints {
        let mut h = Hints::default();
        let strs = |x: &serde_json::Value| -> Vec<String> {
            x.as_array()
                .map(|a| a.iter().filter_map(|s| s.as_str().map(String::from)).collect())
                .unwrap_or_default()
        };
        h.protocols = strs(&v["protocols"]).into_iter().collect();
        h.exclude = strs(&v["exclude_pins"]).into_iter().collect();
        for r in v["reject"].as_array().into_iter().flatten() {
            let Some(p) = r["protocol"].as_str() else { continue };
            // the lines as a list, or as a reading's roles ({role: line})
            let lines: std::collections::BTreeSet<String> = match r["pins"].as_object() {
                Some(m) => m.values().filter_map(|x| x.as_str().map(String::from)).collect(),
                None => strs(&r["lines"]).into_iter().collect(),
            };
            if !lines.is_empty() {
                h.reject.push((p.to_string(), lines));
            }
        }
        h.groups = v["groups"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|g| strs(g).into_iter().collect::<std::collections::BTreeSet<String>>())
            .filter(|g| !g.is_empty())
            .collect();
        if let Some(m) = v["pins"].as_object() {
            for (pin, i) in m {
                let p = PinHint {
                    protocol: i["protocol"].as_str().map(String::from),
                    role: i["role"].as_str().map(String::from),
                    baud: i["baud"].as_f64(),
                };
                if !h.protocols.is_empty()
                    && let Some(proto) = &p.protocol
                {
                    h.protocols.insert(proto.clone());
                }
                h.pins.insert(pin.clone(), p);
            }
        }
        // the I2C buses named: each of `buses` (a decode spec's), else the one SCL and the SDAs of the pin hints
        let mut named: Vec<(String, String)> = v["buses"]
            .as_array()
            .into_iter()
            .flatten()
            .filter(|b| b["protocol"] == "i2c")
            .filter_map(|b| {
                Some((
                    b["pins"]["scl"].as_str()?.to_string(),
                    b["pins"]["sda"].as_str()?.to_string(),
                ))
            })
            .collect();
        if named.is_empty() {
            let of = |role: &str| -> Vec<String> {
                h.pins
                    .iter()
                    .filter(|(_, p)| p.protocol.as_deref() == Some("i2c") && p.role.as_deref() == Some(role))
                    .map(|(n, _)| n.clone())
                    .collect()
            };
            let (scl, sda) = (of("scl"), of("sda"));
            if scl.len() == 1 {
                named = sda.into_iter().map(|d| (scl[0].clone(), d)).collect();
            }
        }
        h.i2c_named = named;
        // the settings: each bus's params, each pin hint's other keys
        for b in v["buses"].as_array().into_iter().flatten() {
            let (Some(p), Some(pins)) = (b["protocol"].as_str(), b["pins"].as_object()) else {
                continue;
            };
            let bus = Setting {
                protocol: p.into(),
                roles: pins
                    .iter()
                    .filter_map(|(r, l)| Some((r.clone(), l.as_str()?.to_string())))
                    .collect(),
                params: b["params"].as_object().cloned().unwrap_or_default(),
            };
            if !bus.params.is_empty() {
                h.settings.push(bus.clone());
            }
            h.buses.push(bus);
        }
        if let Some(m) = v["pins"].as_object() {
            for (line, i) in m {
                let (Some(p), Some(o)) = (i["protocol"].as_str(), i.as_object()) else {
                    continue;
                };
                let rest: serde_json::Map<String, serde_json::Value> = o
                    .iter()
                    .filter(|(k, _)| *k != "protocol" && *k != "role")
                    .map(|(k, x)| (k.clone(), x.clone()))
                    .collect();
                if !rest.is_empty() {
                    h.settings.push(Setting {
                        protocol: p.into(),
                        roles: [(i["role"].as_str().unwrap_or("").to_string(), line.clone())].into(),
                        params: rest,
                    });
                }
            }
        }
        h
    }

    /// The settings of `protocol` on any of `lines`, merged (Python's `staged._given`: buses' params, then pins').
    pub fn given<'a>(
        &self,
        protocol: &str,
        lines: impl IntoIterator<Item = &'a str> + Clone,
    ) -> serde_json::Map<String, serde_json::Value> {
        let mut out = serde_json::Map::new();
        for s in &self.settings {
            if s.protocol == protocol && lines.clone().into_iter().any(|l| s.roles.values().any(|x| x == l)) {
                for (k, v) in &s.params {
                    out.insert(k.clone(), v.clone());
                }
            }
        }
        out
    }

    /// Each line's UART settings (its pin hint's baud, whatever its protocol, where its settings give none).
    pub fn uart_given(&self) -> std::collections::BTreeMap<String, uart::Given> {
        let mut lines: std::collections::BTreeSet<&str> = self.pins.keys().map(|s| s.as_str()).collect();
        for s in self.settings.iter().filter(|s| s.protocol == "uart") {
            lines.extend(s.roles.values().map(|s| s.as_str()));
        }
        let mut out = std::collections::BTreeMap::new();
        for l in lines {
            let mut g = uart::Given::of(&self.given("uart", [l]));
            if g.baud.is_none() {
                g.baud = self.pins.get(l).and_then(|p| p.baud);
            }
            if g != uart::Given::default() {
                out.insert(l.to_string(), g);
            }
        }
        out
    }

    /// What the hints give each line of an SPI bus (Python's `staged.spi_given`): the sampling edge of its mode
    /// (rise: true), its select's active level (`cs_active`), its words' bits (`word_bits`), each line's settings
    /// merged; the clock's say how the bus is read, a select's its active level.
    pub fn spi_given(&self) -> std::collections::BTreeMap<String, spi::Given> {
        let mut out = std::collections::BTreeMap::new();
        for s in self.settings.iter().filter(|s| s.protocol == "spi") {
            for l in s.roles.values() {
                let g = self.given("spi", [l.as_str()]);
                let given = spi::Given {
                    rise: spi_edge(&g).map(|e| e == "rise"),
                    cs_active: spi_cs_active(&g),
                    word_bits: spi_word_bits(&g),
                    views: 0,
                };
                if given != spi::Given::default() {
                    out.insert(l.clone(), given);
                }
            }
        }
        for (clk, &views) in &self.spi_views {
            out.entry(clk.clone()).or_default().views = views;
        }
        out
    }

    /// The nominal bit rate the hints give each CAN line (`bitrate`): read at it.
    pub fn can_bitrates(&self) -> std::collections::BTreeMap<String, f64> {
        let mut out = std::collections::BTreeMap::new();
        for s in self.settings.iter().filter(|s| s.protocol == "can") {
            for l in s.roles.values() {
                if let Some(b) = self.given("can", [l.as_str()]).get("bitrate").and_then(|v| v.as_f64())
                    && b > 0.0
                {
                    out.insert(l.clone(), b);
                }
            }
        }
        out
    }

    /// SCL's rate the hints give an I2C bus, by each of its lines (`freq_hz`).
    pub fn i2c_freq(&self) -> std::collections::BTreeMap<String, f64> {
        let mut out = std::collections::BTreeMap::new();
        for s in self.settings.iter().filter(|s| s.protocol == "i2c") {
            for l in s.roles.values() {
                if let Some(f) = self.given("i2c", [l.as_str()]).get("freq_hz").and_then(|v| v.as_f64()) {
                    out.insert(l.clone(), f);
                }
            }
        }
        out
    }

    /// Whether a reading keeps to the settings the hints give it (Python's `staged.setting_keeps`): a UART's idle
    /// level, parity, data bits and baud; an SPI's sampling edge (its mode); CAN's bitrate.
    pub fn keeps_settings(&self, c: &Candidate) -> bool {
        if self.settings.is_empty() {
            return true;
        }
        let g = self.given(&c.protocol, c.roles.values().map(|s| s.as_str()));
        if g.is_empty() {
            return true;
        }
        let near = |a: Option<f64>, b: f64| a.is_some_and(|a| b != 0.0 && (a / b - 1.0).abs() <= SETTING_RATE_TOL);
        match c.protocol.as_str() {
            "uart" => {
                let u = uart::Given::of(&g);
                let int = |k: &str| c.params.get(k).and_then(|v| v.as_i64());
                if u.idle.is_some_and(|i| int("idle") != Some(i as i64)) {
                    return false;
                }
                let parity = c.params.get("parity").and_then(|v| v.as_str()).unwrap_or("none");
                if u.parity.as_deref().is_some_and(|p| p != parity) {
                    return false;
                }
                let data = int("data_bits").or_else(|| int("L").map(|l| l - 2));
                if u.data_bits.is_some_and(|d| data != Some(d as i64)) {
                    return false;
                }
                if u.baud
                    .is_some_and(|b| !near(c.params.get("baud").and_then(|v| v.as_f64()), b))
                {
                    return false;
                }
                true
            }
            "spi" => {
                let int = |k: &str| c.params.get(k).and_then(|v| v.as_u64());
                spi_edge(&g).is_none_or(|e| c.params.get("sample_edge").and_then(|v| v.as_str()) == Some(e))
                    // (a reading with no select has no active level to keep to)
                    && spi_cs_active(&g).is_none_or(|a| int("cs_active").is_none_or(|x| x == a as u64))
                    && spi_word_bits(&g).is_none_or(|w| {
                        // (a shared bus's targets carry their own)
                        c.params.contains_key("targets") || int("word_bits").unwrap_or(8) == w as u64
                    })
            }
            "can" => g
                .get("bitrate")
                .and_then(|v| v.as_f64())
                .is_none_or(|b| near(c.params.get("bitrate").and_then(|v| v.as_f64()), b)),
            _ => true,
        }
    }

    /// The lines of the I2C buses the hints say address their targets with 10 bits (`addr_bits`: 10).
    pub fn i2c_ten_bit_lines(&self) -> std::collections::BTreeSet<String> {
        let mut out = std::collections::BTreeSet::new();
        for s in self.settings.iter().filter(|s| s.protocol == "i2c") {
            for l in s.roles.values() {
                if self
                    .given("i2c", [l.as_str()])
                    .get("addr_bits")
                    .and_then(|v| v.as_f64())
                    == Some(10.0)
                {
                    out.insert(l.clone());
                }
            }
        }
        out
    }

    /// An I2C reading the hints say addresses its targets with 10 bits (`addr_bits`: 10).
    pub fn i2c_ten_bit(&self, c: &Candidate) -> bool {
        c.protocol == "i2c"
            && self
                .given("i2c", c.roles.values().map(|s| s.as_str()))
                .get("addr_bits")
                .and_then(|v| v.as_f64())
                == Some(10.0)
    }

    /// An SPI reading the hints say sends each word least significant bit first (`bit_order`: lsb).
    pub fn lsb_first(&self, c: &Candidate) -> bool {
        c.protocol == "spi"
            && self
                .given("spi", c.roles.values().map(|s| s.as_str()))
                .get("bit_order")
                .and_then(|v| v.as_str())
                == Some("lsb")
    }

    /// An SPI's words read least significant bit first where the hints say so (`lsb_first`).
    pub fn order_bits(&self, c: &mut Candidate) {
        if !self.lsb_first(c) {
            return;
        }
        let data: Vec<String> = (c.roles.iter())
            .filter(|(r, _)| spi::is_data_role(r))
            .map(|(_, l)| l.clone())
            .collect();
        // (a display's words of nine bits are bytes by now: claim::first_bit_dc)
        let bits = c.params.get("word_bits").filter(|_| !c.params.contains_key("dc"));
        let word = bits.and_then(|v| v.as_u64()).unwrap_or(8) as usize;
        c.layers = claim::lsb_first(&c.layers, &data, word);
        c.params.insert("bit_order".into(), serde_json::json!("lsb"));
    }

    /// Whether a reading keeps to the hints: a protocol asked for, and each of its pins in the protocol and role
    /// named for it (an SPI's data roles: data0, data1 ... answer mosi and miso, and the other way round).
    pub fn allows(&self, c: &Candidate) -> bool {
        if !self.protocols.is_empty() && !self.protocols.contains(&c.protocol) {
            return false;
        }
        if !self.keeps_settings(c) {
            return false;
        }
        if !self.reject.is_empty() || !self.groups.is_empty() {
            let lines: std::collections::BTreeSet<String> = c.roles.values().cloned().collect();
            if self.reject.iter().any(|(p, ls)| *p == c.protocol && *ls == lines) {
                return false;
            }
            if self
                .groups
                .iter()
                .any(|g| !g.is_disjoint(&lines) && !lines.is_subset(g))
            {
                return false;
            }
        }
        // (several HX711s on one clock are read a line at a time, each its `data`)
        let data = |r: &str| spi::is_data_role(r) || r == "data";
        c.roles.iter().all(|(role, pin)| match self.pins.get(pin) {
            None => true,
            Some(h) => {
                h.protocol.as_ref().is_none_or(|p| *p == c.protocol)
                    && h.role.as_ref().is_none_or(|r| {
                        r == role || (["spi", "hx711"].contains(&c.protocol.as_str()) && data(role) && data(r))
                    })
            }
        })
    }
}

/// The claims on a part's lines (built up protocol by protocol), under the hints.
pub fn analyze(view: &View, hints: &serde_json::Value) -> Vec<Claim> {
    analyze_full(view, hints).0
}

/// The claims on a part's lines after the upper stage, and the relations it found (a UART pair's SCPI). The device
/// packs are the hints' (`devices`: path patterns as Python's `analyze --devices`, "i2c/**", "!spi/**";
/// `device_dirs`: directories of packs beside WireSkein's, a definitions directory's `devices/`); neither given,
/// every built-in pack.
pub fn analyze_full(view: &View, hints: &serde_json::Value) -> (Vec<Claim>, Vec<serde_json::Value>) {
    analyze_with_packs(view, hints, &devices::PackSet::from_hints(hints))
}

/// The claims after the upper stage with the device packs a caller picks (`devices::PackSet::chosen`); the hints'
/// `devices` and `device_dirs` are not read.
pub fn analyze_with_packs(
    view: &View,
    hints: &serde_json::Value,
    packs: &devices::PackSet,
) -> (Vec<Claim>, Vec<serde_json::Value>) {
    upper::stage_with_packs(analyze_engine(view, hints), view.rate, packs)
}

/// The engine's claims under the hints, before the upper stage (for a caller with an upper stage of its own:
/// Python's, with its device packs and definitions directories).
pub fn analyze_engine(view: &View, hints: &serde_json::Value) -> Vec<Claim> {
    let Some(view) = &without_a_counter(view, hints) else {
        return vec![];
    };
    let read = |v: &View| read_once(v, hints);
    let mut claims = copies::settle(view, hints, read(view), read);
    named::add(view, hints, &mut claims);
    claims
}

/// The lines a bus is looked for on: without a counter's upper bits (`halved`; none left where the lines are one
/// counter's and nothing else), where the hints name nothing to be read.
fn without_a_counter<'a>(view: &View<'a>, hints: &serde_json::Value) -> Option<View<'a>> {
    let h = Hints::from_json(hints);
    let mut of = view.clone();
    if !(h.protocols.is_empty() && h.pins.is_empty() && h.buses.is_empty() && h.groups.is_empty()) {
        return Some(of);
    }
    of.channels.retain(|c| !h.exclude.contains(c.name));
    if halved::one_counter(&of) {
        return None;
    }
    let upper = halved::upper_bits(&of);
    of.channels.retain(|c| !upper.contains(&c.name));
    Some(of)
}

/// The claims chosen of every reading. A long part is searched in a few places first (`scout`), and read whole for what
/// they agree on where nothing is hinted.
fn searched(view: &View, hints: &serde_json::Value) -> Vec<Claim> {
    let whole = |v: &View| choose(readings(v, hints));
    let known = Hints::from_json(hints).none().then(|| scout::claims(view, whole));
    known.flatten().unwrap_or_else(|| whole(view))
}

fn read_once(view: &View, hints: &serde_json::Value) -> Vec<Claim> {
    let mut claims = searched(view, hints);
    displays_without_select(view, hints, &mut claims);
    spi::command_lines_of_claims(view, &mut claims);
    spi::quiet_lines_of_claims(view, &mut claims);
    three_lines_and_no_select(hints, &mut claims);
    pdm::no_claims(view, hints, &mut claims);
    claims
}

/// An SPI of three data lines and no select is no surer than ambiguous, but where the hints name its clock: an SPI has
/// one, two or four, and a JTAG too coarsely recorded to be followed is just such three (TMS, TDI, TDO), all in whole
/// bytes where its adapter clocks it by eights (`_engines.three_lines_and_no_select`).
fn three_lines_and_no_select(hints: &serde_json::Value, claims: &mut [Claim]) {
    for c in claims.iter_mut().filter(|c| c.protocol == "spi" && c.roles.len() == 4) {
        let named = c.roles.get("clk").is_some_and(|l| hints["pins"].get(l).is_some());
        if !named && c.roles.contains_key("data2") {
            c.margin = 0.0;
            c.verdict = "ambiguous".into();
        }
    }
}

/// A display with no select of its own, claimed as two targets of one bus (what is sent while its command line is low,
/// as if that line were a select, and the rest): the one claim of that bus, its clock and data read by themselves, where
/// that line then tells its commands (`display`).
fn displays_without_select(view: &View, hints: &serde_json::Value, claims: &mut Vec<Claim>) {
    let data = |c: &Claim| -> Vec<String> {
        let of = c.roles.iter().filter(|(r, _)| spi::is_data_role(r));
        of.map(|(_, l)| l.clone()).collect()
    };
    let spi_bus = |c: &&Claim| c.protocol == "spi" && c.bus.is_some();
    let mut found = vec![];
    for free in claims.iter().filter(spi_bus).filter(|c| !c.roles.contains_key("cs")) {
        let on: Vec<&Claim> = claims.iter().filter(|c| c.bus == free.bus).collect();
        let Some(dc) = on.iter().find_map(|c| c.roles.get("cs")).filter(|_| on.len() == 2) else {
            continue;
        };
        let lines: Vec<String> = data(free).into_iter().chain(free.roles.get("clk").cloned()).collect();
        if on.iter().any(|c| data(c) != data(free)) || hints["pins"].get(dc).is_some() {
            continue;
        }
        let part = |keep: &dyn Fn(&str) -> bool| View {
            rate: view.rate,
            n_samples: view.n_samples,
            channels: view.channels.iter().filter(|c| keep(c.name)).copied().collect(),
        };
        let mut alone = choose(readings(&part(&|n| lines.iter().any(|l| l == n)), hints));
        alone.retain(|c| c.protocol == "spi" && c.bus.is_none() && !c.roles.contains_key("cs"));
        spi::command_lines_of_claims(&part(&|n| n == dc || lines.iter().any(|l| l == n)), &mut alone);
        if let Some(c) = alone.into_iter().find(|c| c.roles.values().any(|l| l == dc)) {
            found.push((free.bus.clone(), c));
        }
    }
    for (bus, claim) in found {
        let at = claims.iter().position(|c| c.bus == bus).unwrap_or(0);
        claims[at] = claim;
        claims.retain(|c| c.bus != bus);
    }
}

/// Every reading of a part's lines the hints allow, before the claims are chosen (a decode spec's bus is read
/// whether or not it is claimed).
pub fn readings(view: &View, hints: &serde_json::Value) -> Vec<Candidate> {
    let h = Hints::from_json(hints);
    // (a reading refused takes no line from another as well: a line's SENT refused, its UART is read)
    if h.none() {
        return candidates(view);
    }
    let kept = View {
        rate: view.rate,
        n_samples: view.n_samples,
        channels: view
            .channels
            .iter()
            .filter(|c| !h.exclude.contains(c.name))
            .copied()
            .collect(),
    };
    let mut cands = candidates_of(&kept, &h);
    cands.retain(|c| h.allows(c));
    // an SPI's bit order the hints give: its words read least significant bit first
    cands.iter_mut().for_each(|c| h.order_bits(c));
    // an I2C's 10-bit addresses the hints give: its transactions read so
    for c in cands.iter_mut().filter(|c| h.i2c_ten_bit(c)) {
        c.layers = claim::i2c_ten_bit(&c.layers);
        c.params.insert("addr_bits".into(), serde_json::json!(10));
    }
    cands
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_line_round_an_i2c_is_no_select_whichever_line_is_the_clock() {
        let c = |p: &str, score: f64, roles: &[(&str, &str)]| Candidate {
            protocol: p.into(),
            roles: roles.iter().map(|(r, l)| (r.to_string(), l.to_string())).collect(),
            score,
            alt: None,
            params: Default::default(),
            evidence: Default::default(),
            layers: claim::raw("{}".into()),
        };
        let i2c = |score| c("i2c", score, &[("scl", "A"), ("sda", "B")]);
        for (clk, data) in [("A", "B"), ("B", "A")] {
            let spi = || c("spi", 0.857, &[("clk", clk), ("data0", data), ("cs", "TRIG")]);
            let read = |v: Vec<Candidate>| choose(v).into_iter().map(|c| c.protocol).collect::<Vec<_>>();
            assert_eq!(read(vec![spi(), i2c(1.0)]), ["i2c"]);
            assert_eq!(read(vec![spi(), i2c(0.7)]), ["spi"]);
        }
    }

    #[test]
    fn hints_keep_readings_to_them() {
        let h = Hints::from_json(
            &serde_json::json!({"protocols": ["uart"], "pins": {"A": {"protocol": "uart", "role": "data", "baud": 9600}}, "exclude_pins": ["B"]}),
        );
        assert!(h.protocols.contains("uart") && h.exclude.contains("B") && h.pins["A"].baud == Some(9600.0));
        let c = |p: &str, role: &str| Candidate {
            protocol: p.into(),
            roles: [(role.to_string(), "A".to_string())].into(),
            score: 0.9,
            alt: None,
            // (read at the baud given)
            params: serde_json::json!({"baud": 9600.0}).as_object().cloned().unwrap(),
            evidence: Default::default(),
            layers: claim::raw("{}".into()),
        };
        assert!(h.allows(&c("uart", "data")) && !h.allows(&c("i2c", "sda")) && !h.allows(&c("uart", "tx")));
    }

    #[test]
    fn readings_refused_and_lines_kept_together() {
        let h = Hints::from_json(&serde_json::json!({
            "reject": [{"protocol": "uart", "lines": ["A"]}, {"protocol": "spi", "pins": {"clk": "C", "data0": "D"}}],
            "groups": [["C", "D", "E"]]
        }));
        let c = |p: &str, roles: &[(&str, &str)]| Candidate {
            protocol: p.into(),
            roles: roles.iter().map(|(r, l)| (r.to_string(), l.to_string())).collect(),
            score: 0.9,
            alt: None,
            params: Default::default(),
            evidence: Default::default(),
            layers: claim::raw("{}".into()),
        };
        assert!(!h.allows(&c("uart", &[("data", "A")])));
        assert!(h.allows(&c("uart", &[("data", "B")])) && h.allows(&c("dmx512", &[("data", "A")])));
        assert!(!h.allows(&c("spi", &[("clk", "C"), ("data0", "D")])));
        assert!(h.allows(&c("spi", &[("clk", "C"), ("data0", "D"), ("cs", "E")])));
        // a reading across the group's edge: some of its lines in it, some not
        assert!(!h.allows(&c("i2c", &[("scl", "C"), ("sda", "F")])));
        assert!(h.allows(&c("uart", &[("data", "E")])));
    }

    #[test]
    fn settings_narrow_readings() {
        let h = Hints::from_json(&serde_json::json!({
            "buses": [{"protocol": "uart", "pins": {"data": "A"}, "params": {"data_bits": 7, "parity": "even"}},
                      {"protocol": "spi", "pins": {"clk": "C", "data0": "D"}, "params": {"mode": 1, "bit_order": "lsb"}}],
            "pins": {"E": {"protocol": "can", "role": "data", "bitrate": 500000}}
        }));
        let c = |p: &str, roles: &[(&str, &str)], params: serde_json::Value| Candidate {
            protocol: p.into(),
            roles: roles.iter().map(|(r, l)| (r.to_string(), l.to_string())).collect(),
            score: 0.9,
            alt: None,
            params: params.as_object().cloned().unwrap_or_default(),
            evidence: Default::default(),
            layers: claim::raw("{}".into()),
        };
        use serde_json::json;
        assert!(!h.allows(&c("uart", &[("data", "A")], json!({"idle": 1, "L": 10}))));
        assert!(h.allows(&c(
            "uart",
            &[("data", "A")],
            json!({"idle": 1, "L": 10, "parity": "even", "data_bits": 7})
        )));
        assert!(h.allows(&c("uart", &[("data", "B")], json!({"idle": 1, "L": 10}))));
        assert!(!h.allows(&c(
            "spi",
            &[("clk", "C"), ("data0", "D")],
            json!({"sample_edge": "rise"})
        )));
        assert!(h.allows(&c(
            "spi",
            &[("clk", "C"), ("data0", "D")],
            json!({"sample_edge": "fall"})
        )));
        assert!(h.allows(&c("can", &[("data", "E")], json!({"bitrate": 505000.0}))));
        assert!(!h.allows(&c("can", &[("data", "E")], json!({"bitrate": 250000.0}))));
        assert_eq!(h.spi_given().get("C").and_then(|g| g.rise), Some(false));
        assert_eq!(h.uart_given()["A"].lengths, vec![10]);
        assert!(h.lsb_first(&c("spi", &[("clk", "C"), ("data0", "D")], json!({}))));
        assert_eq!(
            spi_edge(json!({"cpol": 1, "cpha": 1}).as_object().unwrap()),
            Some("rise")
        );
        // an SPI's words least significant bit first, the layers' members in their order
        let lay = claim::raw(
            r#"{"words":[{"pin":"D","s":1,"e":2,"value":1}],"transfers":[{"s":1,"D":"01c0","e":2}]}"#.into(),
        );
        assert_eq!(
            claim::lsb_first(&lay, &["D".into()], 8).get(),
            r#"{"words":[{"pin":"D","s":1,"e":2,"value":128}],"transfers":[{"s":1,"D":"8003","e":2}]}"#
        );
    }

    #[test]
    fn settings_given_whole_read_a_lone_item() {
        // a lone 'U' (8N1, 10 samples a bit) at 30, each bit the other level: no reading of the line's own, one of
        // the settings given
        let e: Vec<i64> = (0..10).map(|k| 30 + 10 * k).collect();
        let v = View::new(1e6, 500, vec![Channel::new("A", 1, &e)]).unwrap();
        let hints = serde_json::json!({"pins": {"A": {"protocol": "uart", "role": "data", "baud": 100000,
            "data_bits": 8, "parity": "none", "idle": 1}}, "buses": [{"protocol": "uart", "pins": {"data": "A"}}]});
        let r = readings(&v, &hints);
        let u = r.iter().find(|c| c.protocol == "uart").expect("a reading");
        assert_eq!(u.evidence["reading_only"], true);
        assert!(
            u.layers.get().contains(r#""chars":[{"s":30,"value":85,"ok":true}]"#),
            "{}",
            u.layers.get()
        );
        assert!(choose(r).iter().all(|c| c.protocol != "uart"));
        // its baud alone: a character of eight bits and no parity, where the line is framed so; at another baud, or
        // without one, nothing is read
        let read = |pin: serde_json::Value| {
            let r = readings(&v, &serde_json::json!({ "pins": { "A": pin } }));
            r.iter()
                .find(|c| c.protocol == "uart")
                .map(|c| c.layers.get().contains(r#""value":85,"ok":true"#))
        };
        assert_eq!(
            read(serde_json::json!({"protocol": "uart", "role": "data", "baud": 100000})),
            Some(true)
        );
        assert_eq!(
            read(serde_json::json!({"protocol": "uart", "role": "data", "baud": 100000, "data_bits": 8})),
            Some(true)
        );
        assert_eq!(
            read(serde_json::json!({"protocol": "uart", "role": "data", "baud": 19200})),
            None
        );
        assert_eq!(read(serde_json::json!({"protocol": "uart", "role": "data"})), None);
    }

    #[test]
    fn an_empty_part_has_no_claims() {
        let v = View::new(1e6, 1000, vec![Channel::new("A", 1, &[])]).unwrap();
        assert!(analyze(&v, &serde_json::Value::Null).is_empty());
    }
}
