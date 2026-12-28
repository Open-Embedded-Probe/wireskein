//! A serial flash's commands over one, two and four data lines (dual and quad SPI): each selection read phase by
//! phase as its command says - the command on IO0, the address and the mode bits on one, two or four lines, dummy
//! clocks, the data on its own number of lines. The commands are the JEDEC-style parts' common ones, from their
//! datasheets.
//!
//! Read as plain SPI such a bus is nothing: 52 clocks of a quad I/O read are no whole bytes, and each line's bits by
//! themselves are a quarter of the data's. What tells it: every selection's first eight bits on one line are a
//! command's code, its clocks are what the command asks for, and the other lines move only where the command puts
//! them - still through the command, the address on one line, the dummy clocks.

use crate::Candidate;
use crate::kernels::deglitch;
use crate::sampled::Sampled;
use crate::spi::{AS_IS, Given, clock_of, width as settle, windows};
use crate::view::{Channel, View};
use serde_json::{Map, Value, json};
use std::collections::BTreeMap;

/// One command of a serial flash.
#[derive(Debug, PartialEq)]
pub struct Cmd {
    pub code: u8,
    pub name: &'static str,
    /// address bytes, on this many lines (0: none)
    pub addr: usize,
    pub on: usize,
    /// clocks of mode bits (on the address's lines) and of none
    pub mode: usize,
    pub dummy: usize,
    /// lines of the data (0: none), sent back by the part or not
    pub data: usize,
    pub back: bool,
}

#[allow(clippy::too_many_arguments)]
const fn c(
    code: u8,
    name: &'static str,
    addr: usize,
    on: usize,
    mode: usize,
    dummy: usize,
    data: usize,
    back: bool,
) -> Cmd {
    Cmd {
        code,
        name,
        addr,
        on,
        mode,
        dummy,
        data,
        back,
    }
}

pub const COMMANDS: [Cmd; 53] = [
    c(0x03, "READ", 3, 1, 0, 0, 1, true),
    c(0x13, "READ_4B", 4, 1, 0, 0, 1, true),
    c(0x0B, "FAST_READ", 3, 1, 0, 8, 1, true),
    c(0x0C, "FAST_READ_4B", 4, 1, 0, 8, 1, true),
    c(0x3B, "DUAL_OUTPUT_READ", 3, 1, 0, 8, 2, true),
    c(0x3C, "DUAL_OUTPUT_READ_4B", 4, 1, 0, 8, 2, true),
    c(0xBB, "DUAL_IO_READ", 3, 2, 4, 0, 2, true),
    c(0xBC, "DUAL_IO_READ_4B", 4, 2, 4, 0, 2, true),
    c(0x6B, "QUAD_OUTPUT_READ", 3, 1, 0, 8, 4, true),
    c(0x6C, "QUAD_OUTPUT_READ_4B", 4, 1, 0, 8, 4, true),
    c(0xEB, "QUAD_IO_READ", 3, 4, 2, 4, 4, true),
    c(0xEC, "QUAD_IO_READ_4B", 4, 4, 2, 4, 4, true),
    c(0x02, "PAGE_PROGRAM", 3, 1, 0, 0, 1, false),
    c(0x12, "PAGE_PROGRAM_4B", 4, 1, 0, 0, 1, false),
    c(0xA2, "DUAL_PAGE_PROGRAM", 3, 1, 0, 0, 2, false),
    c(0x32, "QUAD_PAGE_PROGRAM", 3, 1, 0, 0, 4, false),
    c(0x34, "QUAD_PAGE_PROGRAM_4B", 4, 1, 0, 0, 4, false),
    c(0x38, "QUAD_IO_PAGE_PROGRAM", 3, 4, 0, 0, 4, false),
    c(0x3E, "QUAD_IO_PAGE_PROGRAM_4B", 4, 4, 0, 0, 4, false),
    c(0x20, "SECTOR_ERASE", 3, 1, 0, 0, 0, false),
    c(0x21, "SECTOR_ERASE_4B", 4, 1, 0, 0, 0, false),
    c(0x52, "BLOCK_ERASE_32K", 3, 1, 0, 0, 0, false),
    c(0x5C, "BLOCK_ERASE_32K_4B", 4, 1, 0, 0, 0, false),
    c(0xD8, "BLOCK_ERASE", 3, 1, 0, 0, 0, false),
    c(0xDC, "BLOCK_ERASE_4B", 4, 1, 0, 0, 0, false),
    c(0xC7, "CHIP_ERASE", 0, 0, 0, 0, 0, false),
    c(0x60, "CHIP_ERASE", 0, 0, 0, 0, 0, false),
    c(0x9F, "READ_ID", 0, 0, 0, 0, 1, true),
    c(0x90, "READ_MAKER_ID", 3, 1, 0, 0, 1, true),
    c(0x4B, "READ_UNIQUE_ID", 0, 0, 0, 32, 1, true),
    c(0x5A, "READ_SFDP", 3, 1, 0, 8, 1, true),
    c(0x05, "READ_STATUS", 0, 0, 0, 0, 1, true),
    c(0x35, "READ_STATUS_2", 0, 0, 0, 0, 1, true),
    c(0x15, "READ_STATUS_3", 0, 0, 0, 0, 1, true),
    c(0x01, "WRITE_STATUS", 0, 0, 0, 0, 1, false),
    c(0x31, "WRITE_STATUS_2", 0, 0, 0, 0, 1, false),
    c(0x11, "WRITE_STATUS_3", 0, 0, 0, 0, 1, false),
    c(0x06, "WRITE_ENABLE", 0, 0, 0, 0, 0, false),
    c(0x04, "WRITE_DISABLE", 0, 0, 0, 0, 0, false),
    c(0x50, "WRITE_ENABLE_VOLATILE", 0, 0, 0, 0, 0, false),
    c(0xB7, "ENTER_4B_ADDRESS", 0, 0, 0, 0, 0, false),
    c(0xE9, "EXIT_4B_ADDRESS", 0, 0, 0, 0, 0, false),
    c(0x66, "ENABLE_RESET", 0, 0, 0, 0, 0, false),
    c(0x99, "RESET", 0, 0, 0, 0, 0, false),
    c(0x75, "SUSPEND", 0, 0, 0, 0, 0, false),
    c(0x7A, "RESUME", 0, 0, 0, 0, 0, false),
    c(0xB9, "POWER_DOWN", 0, 0, 0, 0, 0, false),
    c(0xAB, "RELEASE_POWER_DOWN", 0, 0, 0, 0, 0, false),
    c(0x48, "READ_SECURITY", 3, 1, 0, 8, 1, true),
    c(0x42, "PROGRAM_SECURITY", 3, 1, 0, 0, 1, false),
    c(0x44, "ERASE_SECURITY", 3, 1, 0, 0, 0, false),
    c(0x30, "CLEAR_STATUS", 0, 0, 0, 0, 0, false),
    c(0x70, "READ_FLAG_STATUS", 0, 0, 0, 0, 1, true),
];

pub fn command(code: u8) -> Option<&'static Cmd> {
    COMMANDS.iter().find(|x| x.code == code)
}

/// A selection's phases as its clocks [start, end): the command's (none in a continuous read), the address's, the mode
/// bits', the dummy's, the data's; whether its clocks are what the command asks for (whole bytes of data, none past
/// a command without any).
#[derive(Debug, Clone, PartialEq)]
pub struct Phases {
    pub cmd: &'static Cmd,
    pub coded: bool,
    pub addr: (usize, usize),
    pub mode: (usize, usize),
    pub dummy: (usize, usize),
    pub data: (usize, usize),
    pub fits: bool,
}

impl Phases {
    pub fn of(cmd: &'static Cmd, coded: bool, clocks: usize) -> Phases {
        let a = if coded { 8 } else { 0 };
        let b = a + (8 * cmd.addr).checked_div(cmd.on).unwrap_or(0);
        let m = b + cmd.mode;
        let d = m + cmd.dummy;
        let bytes = 8usize.checked_div(cmd.data).unwrap_or(1);
        let fits = if cmd.data > 0 {
            clocks > d && (clocks - d).is_multiple_of(bytes)
        } else {
            clocks == d
        };
        let cut = |x: usize| x.min(clocks);
        Phases {
            cmd,
            coded,
            addr: (cut(a), cut(b)),
            mode: (cut(b), cut(m)),
            dummy: (cut(m), cut(d)),
            data: (cut(d), clocks),
            fits,
        }
    }

    /// Whether line IO`j` is driven at clock k: by the host, or by the part.
    pub fn drives(&self, j: usize, k: usize) -> bool {
        let within = |(a, b): (usize, usize)| a <= k && k < b;
        if self.coded && k < 8 {
            return j == 0;
        }
        if within(self.addr) || within(self.mode) {
            return j < self.cmd.on;
        }
        if within(self.data) {
            return match self.cmd.data {
                1 => j == usize::from(self.cmd.back),
                w => j < w,
            };
        }
        false
    }

    /// The most lines any phase takes.
    pub fn width(&self) -> usize {
        self.cmd.on.max(self.cmd.data).max(1)
    }
}

/// The bits of `n` lines' levels over the clocks [a, b), the highest line's first: a phase's bytes.
fn bytes(io: &[&[u8]], (a, b): (usize, usize)) -> Vec<u8> {
    let bits: Vec<u8> = (a..b).flat_map(|k| io.iter().rev().map(move |l| l[k])).collect();
    bits.as_chunks::<8>()
        .0
        .iter()
        .map(|x| x.iter().fold(0u8, |v, &b| v << 1 | b))
        .collect()
}

fn hex(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02x}")).collect()
}

/// One selection as read.
#[derive(Debug, Clone, PartialEq)]
pub struct Said {
    pub phases: Phases,
    pub addr: String,
    pub mode: String,
    pub data: String,
}

impl Said {
    /// "1-4-4": the lines of the command, the address and the data (0: that phase is not there).
    pub fn lines(&self) -> String {
        let c = self.phases.cmd;
        format!("{}-{}-{}", u8::from(self.phases.coded), c.on, c.data)
    }
}

/// One selection's levels, `io[j]` line IO`j`'s at each clock, read by its phases.
fn said(phases: Phases, io: &[&[u8]]) -> Said {
    let c = phases.cmd;
    let on = &io[..c.on.max(1).min(io.len())];
    let data = match c.data {
        0 => vec![],
        1 => bytes(&io[usize::from(c.back).min(io.len() - 1)..][..1], phases.data),
        w => bytes(&io[..w.min(io.len())], phases.data),
    };
    Said {
        addr: if c.on > 0 {
            hex(&bytes(on, phases.addr))
        } else {
            String::new()
        },
        mode: hex(&bytes(on, phases.mode)),
        data: hex(&data),
        phases,
    }
}

pub const KNOWN: f64 = 0.9; // the selections whose command is known and whose clocks fit it, this share at least
pub const STRAY: f64 = 0.05; // a line's changes where nothing drives it, this share of its changes at most
pub const BITS: f64 = 6.0; // sure as 1 - 2^(-bits / BITS) of what tells it from chance
pub const LINE_BITS: f64 = 20.0; // one line counts for this many of them at most
pub const NEXT_BITS: f64 = 16.0; // a read's address where the read before it ended: this many (a chance 2^-24, less 8 for the ways tried), twice at most
pub const CODES: f64 = 256.0 / COMMANDS.len() as f64;

/// A bus read as a serial flash's.
#[derive(Debug, Clone)]
pub struct Read {
    /// the lines (indices into the ones given), IO0 first
    pub io: Vec<usize>,
    /// of those, the numbers nothing in the capture tells apart (their order as given, or by their names)
    pub unordered: Vec<usize>,
    /// each selection as read, None where its command is none known
    pub said: Vec<Option<Said>>,
    /// what tells it from chance, in bits; the share of its selections whose clocks fit their command
    pub bits: f64,
    pub fits: f64,
    /// the lines' changes where nothing drives them
    pub stray: usize,
    /// of `io`, the lines IO1 may be: the phases are the same with each
    first: Vec<usize>,
}

impl Read {
    /// How sure it is, as a score.
    pub fn sure(&self) -> f64 {
        (1.0 - 2f64.powf(-self.bits / BITS)) * self.fits
    }
}

/// The phases of every selection with IO0 and IO1 the levels `a`, `b` (at each of the selections' clocks), each a
/// command's, or a continuous read's: one whose mode bits 5 and 4 are 1 and 0 is followed by one without its command.
fn phases_of(frames: &[(usize, usize)], a: &[u8], b: &[u8]) -> Vec<Option<Phases>> {
    let mut on: Option<&'static Cmd> = None;
    frames
        .iter()
        .map(|&(x, y)| {
            let p = match on {
                Some(c) => Phases::of(c, false, y - x),
                None if y - x < 8 => return None,
                None => Phases::of(command(a[x..x + 8].iter().fold(0, |v, &b| v << 1 | b))?, true, y - x),
            };
            on = None;
            let c = p.cmd;
            // (bits 7..0 from the first of the mode's clocks: 5 and 4 on IO1 and IO0, in its first clock on four
            // lines, in its second on two)
            let k = x + p.mode.0 + usize::from(c.on == 2);
            if c.mode > 0 && p.mode.1 - p.mode.0 == c.mode && b[k] == 1 && a[k] == 0 {
                on = Some(c);
            }
            Some(p)
        })
        .collect()
}

/// How a line's levels keep to what IO`j` does in the selections: (its changes where it is driven, those where nothing
/// drives it, the share of the selections' clocks it is driven at). The clock after a phase that drove it is either's
/// (let go, a line settles where its pull takes it).
/// `past`: the share of the clocks past the command.
fn keeps(frames: &[(usize, usize)], phases: &[Option<Phases>], l: &[u8], j: usize, past: bool) -> (usize, usize, f64) {
    let (mut on, mut off, mut driven, mut all) = (0, 0, 0usize, 0usize);
    for (&(x, y), p) in frames.iter().zip(phases) {
        let Some(p) = p else { continue };
        let mut was = false;
        for k in 0..y - x {
            let d = p.drives(j, k);
            driven += usize::from(d);
            all += usize::from(!(past && p.coded && k < 8));
            if k > 0 && l[x + k] != l[x + k - 1] {
                if d {
                    on += 1;
                } else if !was {
                    off += 1;
                }
            }
            was = d;
        }
    }
    (on, off, driven as f64 / all.max(1) as f64)
}

/// The number a channel's name gives a flash's line (IO1, SD2, DQ3, MISO, WP, HOLD), if any.
fn named(name: &str) -> Option<usize> {
    let n = name.to_ascii_lowercase();
    for j in 0..4 {
        if ["io", "sd", "dq", "data"]
            .iter()
            .any(|p| n.contains(&format!("{p}{j}")))
        {
            return Some(j);
        }
    }
    [("mosi", 0), ("miso", 1), ("wp", 2), ("hold", 3)]
        .iter()
        .find(|(p, _)| n.contains(p))
        .map(|&(_, j)| j)
}

/// The bus of these lines (not the clock's nor the select's) read as a serial flash's with a command of two or four
/// lines, the surest reading: `frames` the selections as ranges of the sampling edges, `v` each line's level at each
/// of them, `outside` how many changes each line has away from the selections. None where no such reading holds.
pub fn read(frames: &[(usize, usize)], v: &[Vec<u8>], lines: &[&Channel], outside: &[usize]) -> Option<Read> {
    if frames.is_empty() {
        return None;
    }
    let mut best: Option<Read> = None;
    for a in 0..v.len() {
        // (IO0 carries every command: most selections begin with a known one, unless they are a continuous read's)
        if !frames
            .iter()
            .any(|&(x, y)| y - x >= 8 && command(v[a][x..x + 8].iter().fold(0, |w, &b| w << 1 | b)).is_some())
        {
            continue;
        }
        for b in 0..v.len() {
            if a == b {
                continue;
            }
            let ph = phases_of(frames, &v[a], &v[b]);
            let good = ph.iter().filter(|p| p.as_ref().is_some_and(|p| p.fits)).count();
            let fits = good as f64 / frames.len() as f64;
            let width = ph.iter().flatten().map(Phases::width).max().unwrap_or(1);
            if fits < KNOWN || width < 2 {
                continue;
            }
            // (each line's bits against a line of no part in the bus, whose changes fall anywhere in the selections;
            // of a bus of two lines, against plain SPI's MISO, still through the command as well)
            let line = |i: usize, j: usize| -> Option<(usize, f64)> {
                let (on, off, share) = keeps(frames, &ph, &v[i], j, width == 2 && j == 1);
                let stray = off + outside[i];
                if on == 0 || stray as f64 > STRAY * (on + stray) as f64 {
                    return None;
                }
                Some((stray, (on as f64 * -share.clamp(1e-3, 1.0).log2()).min(LINE_BITS)))
            };
            // (IO0 moves in the phases of more lines as well: a register's read whose number is such a command's
            // leaves the line still)
            let moves = |i: usize| {
                frames.iter().zip(&ph).any(|(&(x, y), p)| {
                    p.as_ref().is_some_and(|p| {
                        (p.data.0 + 1..y - x).any(|k| p.cmd.data > 1 && v[i][x + k] != v[i][x + k - 1])
                    })
                })
            };
            let (Some((s0, b0)), Some((s1, b1))) = (line(a, 0), line(b, 1)) else {
                continue;
            };
            if !moves(a) || !moves(b) {
                continue;
            }
            let mut io = vec![a, b];
            let (mut stray, mut bits) = (s0 + s1, b0 + b1);
            if width == 4 {
                let mut rest: Vec<((usize, f64), usize)> = (0..v.len())
                    .filter(|&i| i != a && i != b && moves(i))
                    .filter_map(|i| Some((line(i, 2)?, i)))
                    .collect();
                if rest.len() < 2 {
                    continue;
                }
                rest.sort_by(|x, y| x.0.0.cmp(&y.0.0).then(y.0.1.total_cmp(&x.0.1)).then(x.1.cmp(&y.1)));
                rest.truncate(2);
                rest.sort_by_key(|x| x.1);
                for ((s, w), i) in rest {
                    io.push(i);
                    stray += s;
                    bits += w;
                }
            }
            // (each kind of selection once: a command among 256, its clocks of a length whole for it)
            let mut kinds: Vec<(u8, bool)> = ph.iter().flatten().map(|p| (p.cmd.code, p.coded)).collect();
            kinds.sort();
            kinds.dedup();
            bits += kinds.iter().filter(|k| k.1).count() as f64 * (CODES.log2() + 1.0);
            // (of the ways to give the lines their parts, the one leaving the fewest changes unaccounted for)
            if best.as_ref().is_some_and(|x| {
                (x.fits, std::cmp::Reverse(x.stray), x.bits)
                    .partial_cmp(&(fits, std::cmp::Reverse(stray), bits))
                    .is_none_or(|o| o.is_ge())
            }) {
                continue;
            }
            // (IO1 is told by what it answers alone, or by the mode bits before a continuous read, where no other line
            // of the bus fits there as well)
            let first: Vec<usize> = io[1..]
                .iter()
                .copied()
                .filter(|&x| {
                    x == b
                        || (phases_of(frames, &v[a], &v[x]) == ph
                            && match (line(x, 1), line(b, 2)) {
                                (Some(p), Some(q)) => p.0 + q.0 <= s1 + line(x, 2).map_or(0, |y| y.0),
                                _ => false,
                            })
                })
                .collect();
            let said_ = frames
                .iter()
                .zip(&ph)
                .map(|(&(x, y), p)| {
                    let lv: Vec<&[u8]> = io.iter().map(|&i| &v[i][x..y]).collect();
                    // (one whose command is none known: its clocks as they are, no phases told)
                    p.clone().map(|p| said(p, &lv))
                })
                .collect();
            best = Some(Read {
                io,
                unordered: vec![],
                said: said_,
                bits,
                fits,
                stray,
                first,
            });
        }
    }
    let mut r = best?;
    order(&mut r, frames, v, lines);
    Some(r)
}

/// The lines put in order, IO1 one of those it may be: by the addresses, each read's going on where the one before
/// ended, in one order only; else by the channels' names (IO1, SD2, WP); else as the channels stand, those another
/// order would put elsewhere said so (`unordered`).
fn order(r: &mut Read, frames: &[(usize, usize)], v: &[Vec<u8>], lines: &[&Channel]) {
    let mut pool: Vec<usize> = r.io[1..].to_vec();
    pool.sort();
    let mut perms: Vec<Vec<usize>> = vec![vec![]];
    for _ in 0..pool.len() {
        perms = perms
            .into_iter()
            .flat_map(|p| {
                pool.iter()
                    .filter(|x| !p.contains(x))
                    .map(|&x| p.iter().copied().chain([x]).collect())
                    .collect::<Vec<_>>()
            })
            .collect();
    }
    type Way = (usize, Vec<usize>, Vec<Option<Said>>);
    let all: Vec<Way> = perms
        .into_iter()
        .filter(|p| r.first.contains(&p[0]))
        .map(|p| {
            let io: Vec<usize> = r.io[..1].iter().copied().chain(p).collect();
            let s: Vec<Option<Said>> = frames
                .iter()
                .zip(&r.said)
                .map(|(&(x, y), s)| {
                    let lv: Vec<&[u8]> = io.iter().map(|&i| &v[i][x..y]).collect();
                    s.as_ref().map(|s| said(s.phases.clone(), &lv))
                })
                .collect();
            let at = |x: &Said| u64::from_str_radix(&x.addr, 16).ok();
            let on = s
                .windows(2)
                .filter(|w| match (&w[0], &w[1]) {
                    (Some(a), Some(b)) => {
                        !a.data.is_empty() && at(a).is_some() && at(a).map(|x| x + a.data.len() as u64 / 2) == at(b)
                    }
                    _ => false,
                })
                .count();
            (on, io, s)
        })
        .collect();
    let top = all.iter().map(|x| x.0).max().unwrap_or(0);
    let tied: Vec<&Way> = all.iter().filter(|x| x.0 == top).collect();
    let apart: Vec<usize> = (1..r.io.len())
        .filter(|&k| tied.iter().any(|x| x.1[k] != tied[0].1[k]))
        .collect();
    let by_name = tied
        .iter()
        .find(|x| apart.iter().all(|&k| named(lines[x.1[k]].name) == Some(k)));
    let pick = by_name.unwrap_or(&tied[0]);
    r.unordered = if by_name.is_some() { vec![] } else { apart };
    r.io = pick.1.clone();
    r.said = pick.2.clone();
    r.bits += NEXT_BITS * top.min(2) as f64;
}

/// Whether a candidate is a flash's reading, surely enough to stand on its own.
pub fn read_so(c: &Candidate) -> bool {
    c.score >= SURE && c.params.get("commands").is_some_and(|x| x == "flash")
}

pub const SURE: f64 = 0.8; // a flash's reading this sure stands alone for its clock and select
pub const HELD: f64 = 0.95; // the clock's sampling edges inside the select's windows, this share at least

/// The buses of a part read as a serial flash's (`read`): each clock under each select (active low) whose windows
/// hold it, sampled on its rising edge (modes 0 and 3, the only ones such parts have). `given`: what the hints give a
/// bus by its clock; one given another edge or an active-high select is none.
pub fn candidates(view: &View, given: &BTreeMap<String, Given>) -> Vec<Candidate> {
    let mut out = vec![];
    for clk in view.channels.iter().filter(|c| c.edges.len() >= 16) {
        let g = given.get(clk.name).copied().unwrap_or_default();
        if g.rise == Some(false) || g.word_bits.is_some_and(|w| w != 8) {
            continue;
        }
        // (as captured as well: a clock of a few samples a period has runs of a sample of its own)
        let mut seen: Vec<(Vec<i64>, i64)> = vec![];
        for how in [0, AS_IS] {
            let Some(ck) = clock_of(clk, deglitch, how) else {
                continue;
            };
            let k = settle(how, ck.half);
            if seen.iter().any(|x| x.0 == ck.edges) {
                continue;
            }
            seen.push((ck.edges.clone(), k));
            under(view, clk, &ck, k, &g, given, &mut out);
        }
    }
    // (each bus once: the surest)
    let mut kept: Vec<Candidate> = vec![];
    out.sort_by(|a, b| b.score.total_cmp(&a.score));
    for c in out {
        if !kept
            .iter()
            .any(|x| x.roles.get("clk") == c.roles.get("clk") && x.roles.get("cs") == c.roles.get("cs"))
        {
            kept.push(c);
        }
    }
    kept
}

/// `candidates` of one clock as one view takes it, the lines' pulses under k ticks out.
fn under(
    view: &View,
    clk: &Channel,
    ck: &crate::spi::Clock,
    k: i64,
    g: &Given,
    given: &BTreeMap<String, Given>,
    out: &mut Vec<Candidate>,
) {
    let n = view.n_samples;
    {
        for cs in &view.channels {
            let active = given.get(cs.name).and_then(|x| x.cs_active).or(g.cs_active);
            if cs.name == clk.name
                || cs.edges.is_empty()
                || cs.edges.len() * crate::spi::CS_FEWER > ck.edges.len()
                || active == Some(1)
            {
                continue;
            }
            let Some((w, _)) = windows(ck, Some(cs), n, Some(0)) else {
                continue;
            };
            // (a selection the capture starts or ends in is a part of one: left out)
            let spans: Vec<(i64, i64)> = w.iter().copied().filter(|&(a, b)| a > 0 && b < n).collect();
            let at = |x: i64| ck.rises.partition_point(|&r| r < x);
            let held: usize = w.iter().map(|&(a, b)| at(b) - at(a)).sum();
            if (held as f64) < HELD * ck.rises.len() as f64 {
                continue;
            }
            let frames: Vec<(usize, usize)> = spans
                .iter()
                .map(|&(a, b)| (at(a), at(b)))
                .filter(|&(a, b)| b > a)
                .collect();
            if frames.is_empty() {
                continue;
            }
            let lines: Vec<&Channel> = view
                .channels
                .iter()
                .filter(|c| c.name != clk.name && c.name != cs.name && c.edges.len() >= 2)
                .collect();
            let clean: Vec<Vec<i64>> = lines.iter().map(|c| deglitch(c.edges, k)).collect();
            let v: Vec<Vec<u8>> = lines
                .iter()
                .zip(&clean)
                .map(|(c, e)| {
                    let mut j = 0usize;
                    ck.rises
                        .iter()
                        .map(|&t| {
                            while j < e.len() && e[j] <= t {
                                j += 1;
                            }
                            c.initial ^ (j as u8 & 1)
                        })
                        .collect()
                })
                .collect();
            // (a line's changes away from the selections: a clock period past their ends and more, where it is let go)
            let near = (2.0 * ck.half).ceil() as i64;
            let outside: Vec<usize> = clean
                .iter()
                .map(|e| {
                    e.iter()
                        .filter(|&&x| {
                            let i = w.partition_point(|&(a, _)| a - near <= x);
                            i == 0 || x > w[i - 1].1 + near
                        })
                        .count()
                })
                .collect();
            let Some(r) = read(&frames, &v, &lines, &outside) else {
                continue;
            };
            out.push(candidate(&r, clk, cs, &ck.rises, &frames, &v, &lines, k, {
                let before = spans[0].0 - 1;
                ck.initial ^ (ck.edges.partition_point(|&x| x <= before) as u8 & 1)
            }));
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn candidate(
    r: &Read,
    clk: &Channel,
    cs: &Channel,
    t: &[i64],
    frames: &[(usize, usize)],
    v: &[Vec<u8>],
    lines: &[&Channel],
    clean: i64,
    cpol: u8,
) -> Candidate {
    let four = r.io.len() > 2;
    // (a flash's IO0 is its serial input, IO1 its output: a bus of two lines is named so)
    let role = |j: usize| match (four, j) {
        (false, 0) => "mosi".to_string(),
        (false, _) => "miso".to_string(),
        _ => format!("data{j}"),
    };
    let mut roles: BTreeMap<String, String> = Default::default();
    roles.insert("clk".into(), clk.name.into());
    roles.insert("cs".into(), cs.name.into());
    for (j, &i) in r.io.iter().enumerate() {
        roles.insert(role(j), lines[i].name.into());
    }
    let mut params = Map::new();
    params.insert("bit_order".into(), json!("msb"));
    params.insert("sample_edge".into(), json!("rise"));
    params.insert("cs_active".into(), json!(0));
    params.insert("commands".into(), json!("flash"));
    if !r.unordered.is_empty() {
        params.insert(
            "unordered".into(),
            json!(r.unordered.iter().map(|&j| role(j)).collect::<Vec<_>>()),
        );
    }
    let mut evidence = Map::new();
    evidence.insert("mode".into(), json!(if cpol == 1 { 3 } else { 0 }));
    evidence.insert("bits".into(), json!((r.bits * 10.0).round() / 10.0));
    evidence.insert("whole_bytes".into(), json!(r.fits));
    evidence.insert("windows".into(), json!(frames.len()));
    evidence.insert("frames".into(), json!(frames.len()));
    evidence.insert("frames_whole".into(), json!(frames.len()));
    evidence.insert(
        "frames_fit".into(),
        json!(r.said.iter().flatten().filter(|s| s.phases.fits).count()),
    );
    // each selection's bits on each line, as any SPI's, and what they say as the flash's command
    let (mut transfers, mut commands) = (vec![], vec![]);
    for (&(a, b), s) in frames.iter().zip(&r.said) {
        let mut m = Map::new();
        m.insert("s".into(), json!(t[a]));
        m.insert("e".into(), json!(t[b - 1]));
        let mut c = m.clone();
        for &i in &r.io {
            m.insert(
                lines[i].name.to_string(),
                json!(hex(&bytes(&[&v[i][a..b]], (0, (b - a) / 8 * 8)))),
            );
        }
        transfers.push(Value::Object(m));
        if let Some(s) = s {
            if s.phases.coded {
                c.insert("command".into(), json!(format!("{:02x}", s.phases.cmd.code)));
            }
            c.insert("name".into(), json!(s.phases.cmd.name));
            c.insert("lines".into(), json!(s.lines()));
            for (k, x) in [("address", &s.addr), ("mode", &s.mode), ("data", &s.data)] {
                if !x.is_empty() {
                    c.insert(k.into(), json!(x));
                }
            }
        }
        c.insert("ok".into(), json!(s.as_ref().is_some_and(|s| s.phases.fits)));
        commands.push(Value::Object(c));
    }
    // (where each part of a selection lies: the command, the address, the mode bits, the dummy clocks, each byte of
    // the data)
    let mut phases = vec![];
    for (&(a, b), s) in frames.iter().zip(&r.said) {
        let Some(s) = s else { continue };
        let p = &s.phases;
        // (from the middle before a part's first clock to the middle after its last: a byte on four lines is two
        // clocks, from one sampling edge to the other half as wide as it is)
        let edge = |k: usize| match k {
            _ if b - a < 2 => t[a],
            _ if k == a => t[a] - (t[a + 1] - t[a]) / 2,
            _ if k == b => t[b - 1] + (t[b - 1] - t[b - 2]) / 2,
            _ => (t[k - 1] + t[k]) / 2,
        };
        let mut put = |kind: &str, (x, y): (usize, usize), value: Option<&str>| {
            if y > x {
                let mut m = json!({"s": edge(a + x), "e": edge(a + y), "kind": kind});
                match value {
                    Some(v) => m["value"] = json!(v),
                    None => m["clocks"] = json!(y - x),
                }
                phases.push(m);
            }
        };
        if p.coded {
            put("command", (0, 8), Some(&format!("{:02x}", p.cmd.code)));
        }
        put("address", p.addr, Some(&s.addr));
        put("mode", p.mode, Some(&s.mode));
        put("dummy", p.dummy, None);
        let step = 8 / p.cmd.data.max(1);
        for (k, b) in s.data.as_bytes().chunks(2).enumerate() {
            let x = p.data.0 + k * step;
            put("data", (x, x + step), std::str::from_utf8(b).ok());
        }
    }
    let bits = Sampled {
        clock: clk.name.to_string(),
        data: r.io.iter().map(|&i| lines[i].name.to_string()).collect(),
        sample_edge: "rise",
        deglitch: clean,
        t: t.to_vec(),
        values: r.io.iter().map(|&i| v[i].clone()).collect(),
        frames: frames.to_vec(),
        skip: 0,
        conditions: vec![],
        word: 0,
    };
    let layers = crate::claim::raw(
        serde_json::to_string(&json!({ "commands": commands, "phases": phases, "transfers": transfers })).unwrap(),
    );
    Candidate {
        protocol: "spi".into(),
        roles,
        score: r.sure().min(0.99),
        alt: None,
        params,
        evidence,
        layers: crate::sampled::joined(&layers, &bits.members(), ""),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_command_stands_once_and_its_phases_are_whole_clocks() {
        for (i, c) in COMMANDS.iter().enumerate() {
            assert!(COMMANDS[..i].iter().all(|x| x.code != c.code), "{:02x}", c.code);
            assert!(
                (c.on == 0) == (c.addr == 0) && (c.on > 0 || c.mode == 0),
                "{:02x}",
                c.code
            );
            assert!([0, 1, 2, 4].contains(&c.on) && [0, 1, 2, 4].contains(&c.data));
        }
        // a quad I/O read of 16 bytes: 8 + 6 + 2 + 4 + 32 clocks; the next one without its command
        let p = Phases::of(command(0xEB).unwrap(), true, 52);
        assert!(p.fits && p.addr == (8, 14) && p.mode == (14, 16) && p.dummy == (16, 20) && p.data == (20, 52));
        assert!(p.drives(0, 3) && !p.drives(1, 3) && p.drives(3, 9) && !p.drives(0, 17) && p.drives(2, 30));
        assert!(Phases::of(command(0xEB).unwrap(), false, 44).fits);
        // a clock short, and a write enable with a byte after it: not what the commands ask for
        assert!(!Phases::of(command(0xEB).unwrap(), true, 51).fits);
        assert!(!Phases::of(command(0x06).unwrap(), true, 16).fits);
    }

    /// The lines of a flash's selections, each a list of (lines, first line, bytes) and (0, 0, clocks): a level at
    /// each clock, the lines nobody drives held.
    fn levels(windows: &[Vec<(usize, usize, Vec<u8>)>]) -> (Vec<(usize, usize)>, Vec<Vec<u8>>) {
        let (mut v, mut frames) = (vec![vec![]; 4], vec![]);
        let mut now = [0u8, 1, 1, 1];
        for w in windows {
            let a = v[0].len();
            for (on, first, b) in w {
                if *on == 0 {
                    for _ in 0..b[0] {
                        (0..4).for_each(|j| v[j].push(now[j]));
                    }
                    continue;
                }
                let bits: Vec<u8> = b.iter().flat_map(|x| (0..8).rev().map(move |k| x >> k & 1)).collect();
                for c in bits.chunks(*on) {
                    for (j, x) in c.iter().enumerate() {
                        now[first + on - 1 - j] = *x;
                    }
                    (0..4).for_each(|j| v[j].push(now[j]));
                }
            }
            frames.push((a, v[0].len()));
        }
        (frames, v)
    }

    fn read_as(names: [&str; 4], windows: &[Vec<(usize, usize, Vec<u8>)>]) -> Option<Read> {
        let (frames, v) = levels(windows);
        let e = [0i64, 1];
        let lines: Vec<Channel> = names.iter().map(|n| Channel::new(n, 0, &e)).collect();
        // (the lines given out of their order: nothing of it is told by where they stand)
        let turn = [2usize, 0, 3, 1];
        let refs: Vec<&Channel> = turn.iter().map(|&i| &lines[i]).collect();
        read(&frames, &turn.map(|i| v[i].clone()), &refs, &[0; 4])
    }

    fn quad_read(addr: [u8; 3], mode: u8, coded: bool, data: &[u8]) -> Vec<(usize, usize, Vec<u8>)> {
        let mut w = if coded { vec![(1, 0, vec![0xEB])] } else { vec![] };
        w.extend([
            (4, 0, addr.to_vec()),
            (4, 0, vec![mode]),
            (0, 0, vec![4]),
            (4, 0, data.to_vec()),
        ]);
        w
    }

    const DATA: [u8; 16] = [
        0x4b, 0x12, 0xe5, 0x07, 0x93, 0x68, 0xa1, 0xfc, 0x30, 0x5d, 0x86, 0xda, 0x0f, 0x71, 0xc4, 0x2e,
    ];

    #[test]
    fn reads_on_four_lines_that_follow_one_another_tell_which_line_is_which() {
        // (0x71 to 0x81: a carry through every bit. From 0x50 to 0x70 two of the lines the other way round follow on too)
        let w = [
            quad_read([0x12, 0x34, 0x61], 0xA0, true, &DATA),
            quad_read([0x12, 0x34, 0x71], 0xA0, false, &DATA),
            quad_read([0x12, 0x34, 0x81], 0xFF, false, &DATA),
        ];
        let r = read_as(["a", "b", "c", "d"], &w).unwrap();
        assert!(r.unordered.is_empty() && r.sure() > 0.9, "{r:?}");
        let s: Vec<&Said> = r.said.iter().flatten().collect();
        assert_eq!((s[0].lines().as_str(), s[1].lines().as_str()), ("1-4-4", "0-4-4"));
        assert_eq!((s[1].addr.as_str(), s[1].mode.as_str()), ("123471", "a0"));
        assert_eq!(s[2].data, hex(&DATA));
    }

    #[test]
    fn a_lone_quad_read_says_which_lines_it_cannot_tell_apart_but_by_their_names() {
        let w = [quad_read([0x12, 0x34, 0x50], 0xFF, true, &DATA)];
        let r = read_as(["a", "b", "c", "d"], &w).unwrap();
        assert_eq!(r.unordered, [1, 2, 3]);
        let r = read_as(["IO0", "IO1", "IO2", "IO3"], &w).unwrap();
        assert!(r.unordered.is_empty());
        assert_eq!(r.said[0].as_ref().unwrap().data, hex(&DATA));
    }

    #[test]
    fn a_registers_burst_read_whose_number_is_a_dual_command_is_no_flash() {
        // (an IMU's 0x3B read: 0xBB, then MOSI still and the answer on MISO alone)
        let w: Vec<Vec<(usize, usize, Vec<u8>)>> = vec![vec![(1, 0, vec![0xBB]), (1, 1, DATA[..14].to_vec())]];
        assert!(read_as(["a", "b", "c", "d"], &w).is_none());
    }
}
