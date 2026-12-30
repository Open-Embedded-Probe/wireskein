//! Room for a stream's recording: a stream runs until it is stopped, so it is ended here before the disk its samples
//! are kept on or the memory it is put together in runs out, what it took kept and the reason said (`Ctl::ended`).
//! `driver::capture_with` watches every stream with one, asked at each `Ctl::tell` (about every 200 ms):
//!
//! - the disk: ended with [`DISK_LEFT`] free (half of what was free when it began, when that is less);
//! - the memory: ended when putting it together would take half of what was free when it began ([`EDGE_BYTES`] a
//!   change of a line, or what the driver says it holds: `Room::holds`), or when only [`MEMORY_LEFT`] is free (half
//!   of what was, when that is less).
//!
//! In a browser there is no disk, and the memory is the page's own ([`PAGE_BYTES`]). Where an amount cannot be asked it
//! is not watched.

use crate::live::{Changes, Live};
use crate::parts::{Acquired, Loss};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

/// Free bytes left on the disk.
pub const DISK_LEFT: u64 = 1 << 30;
/// Free bytes left of the memory.
pub const MEMORY_LEFT: u64 = 1 << 30;
/// What a page's module may take of its 4 GiB while it captures (a stream is held in it): the rest is for putting the
/// recording together, which takes it once or twice over.
pub const PAGE_BYTES: u64 = 2 << 30;
/// What a change of a line takes in memory as it is put together and read (its tick, twice over at the most).
pub const EDGE_BYTES: u64 = 16;

/// Why a stream was ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Full {
    Disk,
    Memory,
}

impl Full {
    pub fn name(self) -> &'static str {
        match self {
            Full::Disk => "disk",
            Full::Memory => "memory",
        }
    }
}

/// How the reason of such a loss begins (`short`), and of no other.
const SHORT: &str = "ended before the ";

/// Whether a loss is only that: nothing was dropped of what was taken, so it says nothing of the rate.
pub fn is_short(reason: &str) -> bool {
    reason.starts_with(SHORT)
}

/// What a capture ended for `why` lacks of the length it was to have (None: nothing, or it had none set).
pub fn short(got: &Acquired, asked_s: Option<f64>, why: Full) -> Option<Loss> {
    let parts = got.all_parts();
    let ticks: u64 = parts.iter().filter_map(|p| p.samples).sum();
    let took = ticks as f64 * got.tick_hz.1 as f64 / got.tick_hz.0.max(1) as f64;
    let asked = asked_s.filter(|a| took < a * 0.999)?;
    let what = match why {
        Full::Disk => "disk filled up",
        Full::Memory => "memory ran out",
    };
    Some(Loss::new(
        parts.len() as i64 - 1,
        format!(
            "{SHORT}{what}: {} s of the {} s asked for",
            crate::fmt_g(took),
            crate::fmt_g(asked)
        ),
        true,
    ))
}

type Free = Box<dyn Fn() -> Option<u64> + Send + Sync>;

/// What a stream may take, and what it has taken.
pub struct Room {
    disk: Free,
    memory: Free,
    disk0: Option<u64>,
    memory0: Option<u64>,
    changes: AtomicU64,
    held: AtomicU64,
}

impl Room {
    /// The disk `dir` is on (None: the system's temporary directory's) and this computer's memory.
    pub fn of(dir: Option<PathBuf>) -> Room {
        // (no directory to ask of in a browser: `temp_dir` panics there)
        #[cfg(target_arch = "wasm32")]
        {
            let _ = dir;
            Room::with(|| None, memory_free)
        }
        #[cfg(not(target_arch = "wasm32"))]
        {
            let dir = dir.unwrap_or_else(std::env::temp_dir);
            Room::with(move || disk_free(&dir), memory_free)
        }
    }
    /// With the free bytes of the disk and of the memory asked of these.
    pub fn with(
        disk: impl Fn() -> Option<u64> + Send + Sync + 'static,
        memory: impl Fn() -> Option<u64> + Send + Sync + 'static,
    ) -> Room {
        Room {
            disk0: disk(),
            memory0: memory(),
            disk: Box::new(disk),
            memory: Box::new(memory),
            changes: AtomicU64::new(0),
            held: AtomicU64::new(0),
        }
    }
    /// What came (a watcher's): its changes counted.
    pub fn took(&self, l: &Live) {
        let n: u64 = l
            .spans
            .iter()
            .flat_map(|s| &s.lines)
            .map(|x| match &x.changes {
                Changes::Edges(e) => e.len() as u64,
                Changes::Bins { count, .. } => count.iter().map(|c| *c as u64).sum(),
                Changes::Unknown => 0,
            })
            .sum();
        self.changes.fetch_add(n, Ordering::Relaxed);
    }
    /// A driver whose samples do not go through the spool: the bytes it takes to put together what it has so far.
    pub fn holds(&self, bytes: u64) {
        self.held.store(bytes, Ordering::Relaxed);
    }
    /// What has run out, if anything.
    pub fn full(&self) -> Option<Full> {
        if let Some(d0) = self.disk0
            && (self.disk)().is_some_and(|d| d < DISK_LEFT.min(d0 / 2))
        {
            return Some(Full::Disk);
        }
        let m0 = self.memory0?;
        let need = self.changes.load(Ordering::Relaxed) * EDGE_BYTES + self.held.load(Ordering::Relaxed);
        (need > m0 / 2 || (self.memory)().is_some_and(|m| m < MEMORY_LEFT.min(m0 / 2))).then_some(Full::Memory)
    }
}

/// Free bytes for this user on the disk `dir` is on (None: cannot be asked).
pub fn disk_free(dir: &std::path::Path) -> Option<u64> {
    #[cfg(unix)]
    {
        let s = rustix::fs::statvfs(dir).ok()?;
        Some(s.f_bavail.saturating_mul(s.f_frsize))
    }
    #[cfg(windows)]
    {
        use std::os::windows::ffi::OsStrExt;
        let w: Vec<u16> = dir.as_os_str().encode_wide().chain([0]).collect();
        let mut free = 0u64;
        // SAFETY: a zero-terminated path and a place for one u64; the others are allowed to be null
        let ok = unsafe {
            windows_sys::Win32::Storage::FileSystem::GetDiskFreeSpaceExW(
                w.as_ptr(),
                &mut free,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
            )
        };
        (ok != 0).then_some(free)
    }
    #[cfg(not(any(unix, windows)))]
    {
        let _ = dir;
        None
    }
}

/// Memory that can be taken without swapping (macOS: half of what is there; None: cannot be asked).
pub fn memory_free() -> Option<u64> {
    #[cfg(target_os = "linux")]
    {
        let t = std::fs::read_to_string("/proc/meminfo").ok()?;
        let l = t.lines().find_map(|l| l.strip_prefix("MemAvailable:"))?;
        Some(l.trim().trim_end_matches("kB").trim().parse::<u64>().ok()? * 1024)
    }
    #[cfg(target_os = "macos")]
    {
        let mut n = 0u64;
        let mut len = std::mem::size_of::<u64>();
        // SAFETY: the name is zero-terminated, `n` and `len` are a u64's place and its size
        let r = unsafe {
            libc::sysctlbyname(
                c"hw.memsize".as_ptr(),
                (&mut n as *mut u64).cast(),
                &mut len,
                std::ptr::null_mut(),
                0,
            )
        };
        (r == 0).then_some(n / 2)
    }
    #[cfg(windows)]
    {
        use windows_sys::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};
        // SAFETY: plain numbers, zero is a value of each; its length set as the call asks
        let mut m: MEMORYSTATUSEX = unsafe { std::mem::zeroed() };
        m.dwLength = std::mem::size_of::<MEMORYSTATUSEX>() as u32;
        let ok = unsafe { GlobalMemoryStatusEx(&mut m) };
        (ok != 0).then_some(m.ullAvailPhys)
    }
    #[cfg(target_arch = "wasm32")]
    {
        // (pages of 64 KiB; it never gives any back)
        Some(PAGE_BYTES.saturating_sub((core::arch::wasm32::memory_size(0) as u64) << 16))
    }
    #[cfg(not(any(target_os = "linux", target_os = "macos", windows, target_arch = "wasm32")))]
    {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::driver::Ctl;
    use crate::request::{Mode, Request};
    use std::sync::Arc;

    #[test]
    fn a_stream_ends_before_the_disk_or_the_memory_does() {
        const G: u64 = 1 << 30;
        let r = |d: u64, m: u64| Room {
            disk0: Some(100 * G),
            memory0: Some(8 * G),
            ..Room::with(move || Some(d), move || Some(m))
        };
        assert_eq!(r(2 * G, 4 * G).full(), None);
        assert_eq!(r(G - 1, 4 * G).full(), Some(Full::Disk));
        assert_eq!(r(2 * G, 100 << 20).full(), Some(Full::Memory));
        let x = r(2 * G, 4 * G);
        x.holds(4 * G + 1);
        assert_eq!(x.full(), Some(Full::Memory));
        // little free to begin with: half of it
        assert_eq!(Room::with(|| Some(G / 2), || Some(G / 2)).full(), None);
        // nothing to ask: not watched
        assert_eq!(Room::with(|| None, || None).full(), None);
        #[cfg(any(target_os = "linux", target_os = "macos", windows))]
        assert!(memory_free().unwrap() > 0 && disk_free(&std::env::temp_dir()).unwrap() > 0);
    }

    /// Until stopped, the disk filling as it goes: it ends by itself, what it took kept, no loss, the reason said.
    #[test]
    fn an_endless_stream_is_kept_when_the_disk_fills() {
        let left = Arc::new(AtomicU64::new(4 << 30));
        let l2 = left.clone();
        // (a GiB less each time it is asked)
        let room = Room::with(move || Some(l2.fetch_sub(1 << 30, Ordering::SeqCst)), || None);
        let mut q = Request::new(vec![("A".into(), "D0".into())], 1_000_000, 0);
        q.mode = Mode::Stream;
        q.duration_s = Some(crate::soft::UNTIL_STOPPED_S);
        let ctl = Ctl::new().with_room(Arc::new(room));
        let reg = crate::Registry::new().with(Box::new(crate::demo::Demo));
        let a = reg
            .capture("demo:counter?lines=8", &q, &crate::Open::new("test"), &ctl)
            .unwrap();
        assert_eq!(ctl.ended(), Some(Full::Disk));
        assert_eq!(a.meta["ended_by"], "disk");
        assert!(
            a.lost.is_empty() && a.all_parts()[0].samples.unwrap_or(1) > 0,
            "{:?}",
            a.lost
        );
        assert!(a.meta["stream"]["duration_s"].is_null());
        let said = crate::said::said(std::path::Path::new("x.sr"), &q, &a, false);
        assert!(!said.failed);
        assert!(
            said.lines
                .iter()
                .any(|(err, l)| *err && l.contains("before the disk filled up")),
            "{:?}",
            said.lines
        );
        a.discard();
    }

    /// Of a set length, one ended early is not what was asked for: kept, and a failure.
    #[test]
    fn a_stream_of_a_set_length_ended_early_is_short() {
        let left = Arc::new(AtomicU64::new(4 << 30));
        let room = Room::with(move || Some(left.fetch_sub(1 << 30, Ordering::SeqCst)), || None);
        let mut q = Request::new(vec![("A".into(), "D0".into())], 1_000_000, 0);
        q.mode = Mode::Stream;
        q.duration_s = Some(60.0);
        let ctl = Ctl::new().with_room(Arc::new(room));
        let reg = crate::Registry::new().with(Box::new(crate::demo::Demo));
        let a = reg
            .capture("demo:counter?lines=8", &q, &crate::Open::new("test"), &ctl)
            .unwrap();
        assert!(
            a.lost.len() == 1 && a.lost[0].reason.contains("s of the 60 s asked for"),
            "{:?}",
            a.lost
        );
        assert!(is_short(&a.lost[0].reason));
        assert!(crate::said::said(std::path::Path::new("x.sr"), &q, &a, false).failed);
        // (as long as it was to be: nothing lacks)
        assert_eq!(short(&a, Some(1e-3), Full::Disk), None);
        a.discard();
    }
}
