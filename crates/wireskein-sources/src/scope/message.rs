//! A scope reached not by a stream but by messages, each with an end of its own: on USB (its class for test and
//! measurement, USBTMC), through the VISA library the user has of any maker (written from the IVI Foundation's VPP-4.3
//! and VPP-4.3.2), or on Linux through the kernel's own driver (`/dev/usbtmc0`).

use crate::library::{Of, load};
use std::ffi::{CString, c_char};
use std::io::{Error as IoError, ErrorKind, Result as IoResult};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use wireskein_capture::{Error, Result};

pub(super) trait Message: Send {
    fn write(&mut self, line: &[u8]) -> IoResult<()>;
    /// What comes of an answer within `wait`, and whether that was its end.
    fn read(&mut self, to: &mut [u8], wait: Duration) -> IoResult<(usize, bool)>;
    /// What it was asked or is answering forgotten, on both sides.
    fn clear(&mut self);
}

/// An instrument there is on USB.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct There {
    /// what opens it: VISA's name for it, or the kernel's file
    pub(super) at: String,
    pub(super) serial: String,
    pub(super) what: String,
}

/// Every instrument on USB, by the kernel's driver and by VISA, each once.
pub(super) fn there() -> Vec<There> {
    let mut all = by_kernel();
    if let Some(v) = visa() {
        for t in v.found().unwrap_or_default() {
            if t.serial.is_empty() || !all.iter().any(|a| a.serial == t.serial) {
                all.push(t);
            }
        }
    }
    all
}

/// The one of this serial number, or (none given) the only one there is.
pub(super) fn one(serial: &str) -> Result<There> {
    let mut all = there();
    if !serial.is_empty() {
        all.retain(|t| t.serial == serial);
    }
    match all.len() {
        1 => Ok(all.remove(0)),
        0 => Err(Error::NotFound(format!(
            "scope:usb: no {} found on USB{}",
            if serial.is_empty() {
                "instrument".to_string()
            } else {
                format!("instrument {serial}")
            },
            if visa().is_some() {
                ""
            } else if cfg!(target_os = "linux") {
                " by the kernel's driver (usbtmc), and no VISA library is installed here"
            } else {
                ": no VISA library is installed here (NI-VISA, or the scope's maker's)"
            }
        ))),
        _ => {
            let of: Vec<String> = all
                .iter()
                .map(|t| format!("scope:usb:{} ({})", t.serial, t.what))
                .collect();
            Err(Error::Value(format!(
                "scope:usb: there are {} on USB: give one as {}",
                all.len(),
                of.join(", or ")
            )))
        }
    }
}

pub(super) fn open(at: &str) -> Result<Box<dyn Message>> {
    #[cfg(target_os = "linux")]
    if at.starts_with('/') {
        return Ok(Box::new(kernel::File::open(at)?));
    }
    let v = visa().ok_or_else(|| {
        Error::NotFound(format!(
            "scope:{at}: no VISA library is installed here (NI-VISA, or the scope's maker's); one in another place: \
             {WHERE}=FILE"
        ))
    })?;
    Ok(Box::new(v.open(at)?))
}

// ---------------- VISA ----------------

/// The library's file, where it is not one the system finds.
const WHERE: &str = "WIRESKEIN_VISA";

const MAX_CNT: i32 = 0x3FFF_0006;
const TMO: i32 = 0xBFFF_0015u32 as i32;
const RSRC_NFOUND: i32 = 0xBFFF_0011u32 as i32;
const RSRC_BUSY: i32 = 0xBFFF_0072u32 as i32;
const TMO_VALUE: usize = 0x3FFF_001A;
/// The room its texts need.
const TEXT: usize = 256;

struct Visa {
    of: Of,
}

/// A function of VISA's called: its status. Its numbers of 32 bits are `unsigned long` in the header the specification
/// gives, which some systems have as 64: each goes and comes as a whole word, which is the same number to both.
macro_rules! visa {
    ($v:expr, $name:literal, $($arg:expr => $ty:ty),+ $(,)?) => {{
        let at = $v.of.at($name).ok_or_else(|| {
            Error::Runtime(concat!("the VISA library installed here has no ", $name).into())
        })?;
        // SAFETY: the function's own signature (VPP-4.3.2, appendix A); the pointers are to what lives through the call
        let status: i32 = unsafe {
            let f: unsafe extern "system" fn($($ty),+) -> i32 = std::mem::transmute(at);
            f($($arg),+)
        };
        status
    }};
}

fn text(b: &[u8]) -> String {
    let end = b.iter().position(|c| *c == 0).unwrap_or(b.len());
    String::from_utf8_lossy(&b[..end]).trim().to_string()
}

impl Visa {
    fn manager(&self) -> Result<usize> {
        let mut rm = 0usize;
        let got = visa!(self, "viOpenDefaultRM", &mut rm => *mut usize);
        self.done("starting", 0, got)?;
        Ok(rm)
    }
    fn done(&self, what: &str, vi: usize, got: i32) -> Result<()> {
        if got >= 0 {
            return Ok(());
        }
        let mut b = [0u8; TEXT];
        let said = match got {
            RSRC_BUSY => "another program has it".to_string(),
            RSRC_NFOUND => "it is not there".into(),
            _ if vi == 0 => String::new(),
            _ => {
                visa!(self, "viStatusDesc", vi => usize, got => i32, b.as_mut_ptr().cast() => *mut c_char);
                text(&b)
            }
        };
        Err(Error::Connection(format!("VISA: {what}: {said} (0x{got:08X})")))
    }
    fn close(&self, vi: usize) -> Result<()> {
        visa!(self, "viClose", vi => usize);
        Ok(())
    }
    /// Those on USB; none of them is opened.
    fn found(&self) -> Result<Vec<There>> {
        let rm = self.manager()?;
        let all = self.names(rm);
        self.close(rm)?;
        Ok(all?.into_iter().map(there_of).collect())
    }
    fn names(&self, rm: usize) -> Result<Vec<String>> {
        let (mut list, mut n, mut b) = (0usize, 0usize, [0u8; TEXT]);
        let got = visa!(self, "viFindRsrc", rm => usize, c"USB?*INSTR".as_ptr() => *const c_char,
            &mut list => *mut usize, &mut n => *mut usize, b.as_mut_ptr().cast() => *mut c_char);
        if got == RSRC_NFOUND {
            return Ok(vec![]);
        }
        self.done("looking for instruments", rm, got)?;
        let mut all = vec![text(&b)];
        while all.len() < n && visa!(self, "viFindNext", list => usize, b.as_mut_ptr().cast() => *mut c_char) >= 0 {
            all.push(text(&b));
        }
        self.close(list)?;
        Ok(all)
    }
    fn open(self: &Arc<Visa>, at: &str) -> Result<Session> {
        let name = CString::new(at).map_err(|_| Error::Value(format!("scope:{at}: no name of an instrument")))?;
        let mut s = Session {
            of: self.clone(),
            rm: self.manager()?,
            vi: 0,
        };
        // (without a lock, 2 s to open it)
        let got = visa!(self, "viOpen", s.rm => usize, name.as_ptr() => *const c_char, 0 => usize, 2000 => usize,
            &mut s.vi => *mut usize);
        self.done(&format!("opening {at}"), s.rm, got)?;
        Ok(s)
    }
}

/// `USB0::0x1AB1::0x04CE::DS1ZA1::INSTR`: its maker, its model and its serial number.
fn there_of(at: String) -> There {
    let part = |k: usize| at.split("::").nth(k).unwrap_or_default().to_string();
    let hex = |k| part(k).trim_start_matches("0x").trim_start_matches("0X").to_string();
    There {
        serial: part(3),
        what: format!("an instrument on USB, {}:{}", hex(1), hex(2)),
        at,
    }
}

/// An open instrument.
struct Session {
    of: Arc<Visa>,
    rm: usize,
    vi: usize,
}

impl Drop for Session {
    fn drop(&mut self) {
        if self.vi != 0 {
            let _ = self.of.close(self.vi);
        }
        let _ = self.of.close(self.rm);
    }
}

impl Session {
    fn io<T>(&self, got: Result<T>) -> IoResult<T> {
        got.map_err(|e| IoError::other(e.to_string()))
    }
    fn sent(&self, line: &[u8]) -> Result<usize> {
        let mut n = 0usize;
        let got = visa!(self.of, "viWrite", self.vi => usize, line.as_ptr() => *const u8, line.len() => usize,
            &mut n => *mut usize);
        self.of.done("sending", self.vi, got)?;
        Ok(n)
    }
    fn came(&self, to: &mut [u8], wait: Duration) -> Result<(usize, i32)> {
        let ms = wait.as_millis().clamp(10, 1 << 30) as usize;
        visa!(self.of, "viSetAttribute", self.vi => usize, TMO_VALUE => usize, ms => usize);
        let mut n = 0usize;
        let got = visa!(self.of, "viRead", self.vi => usize, to.as_mut_ptr() => *mut u8, to.len() => usize,
            &mut n => *mut usize);
        if got != TMO {
            self.of.done("reading", self.vi, got)?;
        }
        Ok((n.min(to.len()), got))
    }
}

impl Message for Session {
    fn write(&mut self, line: &[u8]) -> IoResult<()> {
        let n = self.io(self.sent(line))?;
        if n < line.len() {
            return Err(ErrorKind::WriteZero.into());
        }
        Ok(())
    }
    fn read(&mut self, to: &mut [u8], wait: Duration) -> IoResult<(usize, bool)> {
        match self.io(self.came(to, wait))? {
            (0, TMO) => Err(ErrorKind::TimedOut.into()),
            (n, got) => Ok((n, !matches!(got, MAX_CNT | TMO))),
        }
    }
    fn clear(&mut self) {
        let clear = || -> Result<i32> { Ok(visa!(self.of, "viClear", self.vi => usize)) };
        let _ = clear();
    }
}

/// Where it may be: the user's own alone where one is given, else where the system looks.
fn places() -> Vec<PathBuf> {
    if let Some(f) = std::env::var_os(WHERE).filter(|f| !f.is_empty()) {
        return vec![f.into()];
    }
    if cfg!(windows) {
        vec!["visa64.dll".into(), "visa32.dll".into()]
    } else if cfg!(target_os = "macos") {
        vec![
            "/Library/Frameworks/VISA.framework/VISA".into(),
            "/Library/Frameworks/RsVisa.framework/RsVisa".into(),
        ]
    } else {
        vec!["libvisa.so".into(), "libvisa.so.0".into(), "librsvisa.so".into()]
    }
}

/// The library installed here, loaded once and kept.
fn visa() -> Option<Arc<Visa>> {
    static KEPT: Mutex<Option<Arc<Visa>>> = Mutex::new(None);
    let mut kept = KEPT.lock().unwrap_or_else(|e| e.into_inner());
    if kept.is_none() {
        // (a test loads none)
        let of = if cfg!(test) {
            stand_in()
        } else {
            load(places(), None).map(Of::Library)
        };
        *kept = of.map(|of| Arc::new(Visa { of }));
    }
    kept.clone()
}

#[cfg(test)]
fn stand_in() -> Option<Of> {
    Some(Of::StandIn(super::tests::usb::find))
}
#[cfg(not(test))]
fn stand_in() -> Option<Of> {
    None
}

// ---------------- the Linux kernel's driver ----------------

#[cfg(target_os = "linux")]
fn by_kernel() -> Vec<There> {
    if cfg!(test) {
        return vec![];
    }
    kernel::there("/sys/class/usbmisc".as_ref())
}
#[cfg(not(target_os = "linux"))]
fn by_kernel() -> Vec<There> {
    vec![]
}

#[cfg(target_os = "linux")]
pub(super) mod kernel {
    use super::{Message, There};
    use rustix::ioctl::{Getter, NoArg, Setter, ioctl, opcode};
    use std::io::{ErrorKind, Read, Result as IoResult, Write};
    use std::path::Path;
    use std::time::Duration;
    use wireskein_capture::{Error, Result};

    /// Its calls (`linux/usb/tmc.h`).
    const NR: u8 = 91;
    const CLEAR: u32 = opcode::none(NR, 2);
    const SET_TIMEOUT: u32 = opcode::write::<u32>(NR, 10);
    const MSG_IN_ATTR: u32 = opcode::read::<u8>(NR, 24);
    /// Of what the last read says of itself: it was the answer's end.
    const EOM: u8 = 1;

    /// The files it made, each with what its device says of itself.
    pub(in super::super) fn there(class: &Path) -> Vec<There> {
        let mut all: Vec<There> = std::fs::read_dir(class)
            .into_iter()
            .flatten()
            .flatten()
            .filter_map(|d| {
                let name = d.file_name().into_string().ok().filter(|n| n.starts_with("usbtmc"))?;
                // (`device` is its interface; the device itself is above that)
                let of = std::fs::canonicalize(d.path().join("device")).ok()?;
                let of = of.parent()?.to_path_buf();
                let word = |f: &str| {
                    let s = std::fs::read_to_string(of.join(f)).unwrap_or_default();
                    s.trim().to_string()
                };
                let what = format!("{} {}", word("manufacturer"), word("product"));
                Some(There {
                    at: format!("/dev/{name}"),
                    serial: word("serial"),
                    what: match what.trim() {
                        "" => format!("an instrument on USB, {}:{}", word("idVendor"), word("idProduct")),
                        w => w.to_string(),
                    },
                })
            })
            .collect();
        all.sort_by(|a, b| a.at.cmp(&b.at));
        all
    }

    pub(super) struct File(std::fs::File);

    impl File {
        pub(super) fn open(at: &str) -> Result<File> {
            let f = std::fs::File::options().read(true).write(true).open(at);
            f.map(File).map_err(|e| {
                Error::Connection(match e.kind() {
                    ErrorKind::PermissionDenied => format!(
                        "scope: {at} is not this user's to open: give it to them by a udev rule (docs/devices.md §8)"
                    ),
                    ErrorKind::ResourceBusy => format!("scope: {at}: another program has it"),
                    _ => format!("scope: {at}: {e}"),
                })
            })
        }
    }

    impl Message for File {
        fn write(&mut self, line: &[u8]) -> IoResult<()> {
            // (one write is one message)
            let n = self.0.write(line)?;
            if n < line.len() {
                return Err(ErrorKind::WriteZero.into());
            }
            Ok(())
        }
        fn read(&mut self, to: &mut [u8], wait: Duration) -> IoResult<(usize, bool)> {
            // (100 ms is the least it takes)
            let ms = wait.as_millis().clamp(100, 1 << 30) as u32;
            // SAFETY: its own calls, with what each takes
            unsafe { ioctl(&self.0, Setter::<SET_TIMEOUT, u32>::new(ms)) }.ok();
            let n = self.0.read(to)?;
            // SAFETY: as above
            let of = unsafe { ioctl(&self.0, Getter::<MSG_IN_ATTR, u8>::new()) };
            // (a kernel before 5.0 does not say: one that did not fill the room was the last)
            Ok((n, of.map_or(n < to.len(), |a| a & EOM != 0)))
        }
        fn clear(&mut self) {
            // SAFETY: as above
            unsafe { ioctl(&self.0, NoArg::<CLEAR>::new()) }.ok();
        }
    }
}
