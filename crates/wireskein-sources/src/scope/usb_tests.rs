//! Scopes on USB: the stand-ins of the other tests behind a stand-in for a VISA library, whose messages have an end
//! each. A read of an answer that has ended, and a question before the last one's answer was read, are what upsets a
//! real one: both are counted.

use super::more::on_usb;
use super::*;
use std::collections::BTreeMap;
use std::ffi::{CStr, c_char, c_void};

type Answer = Arc<dyn Fn(&str) -> Option<Vec<u8>> + Send + Sync>;

/// What is on USB, by its serial number.
static ON: Mutex<BTreeMap<String, Answer>> = Mutex::new(BTreeMap::new());

#[derive(Default)]
struct Session {
    serial: String,
    /// what is left of the answer
    left: Option<Vec<u8>>,
    closed: bool,
    cleared: u32,
    /// reads with nothing to come, and questions before an answer was read
    upset: u32,
}
static SESSIONS: Mutex<Vec<Session>> = Mutex::new(vec![]);
const MANAGER: usize = 7;
const FIRST: usize = 100;
const LIST: usize = 9;

pub(super) fn plug(serial: &str, answer: impl Fn(&str) -> Option<Vec<u8>> + Send + Sync + 'static) {
    ON.lock().unwrap().insert(serial.into(), Arc::new(answer));
}
fn with<T>(vi: usize, f: impl FnOnce(&mut Session) -> T) -> T {
    let mut all = SESSIONS.lock().unwrap_or_else(|e| e.into_inner());
    let s = &mut all[vi - FIRST];
    assert!(!s.closed, "a call after viClose");
    f(s)
}
fn name_of(serial: &str) -> String {
    format!("USB0::0x1AB1::0x04CE::{serial}::INSTR\0")
}
unsafe fn write_to(to: *mut c_char, s: &str) {
    unsafe { std::ptr::copy_nonoverlapping(s.as_ptr().cast(), to, s.len()) }
}

unsafe extern "system" fn manager(to: *mut usize) -> i32 {
    unsafe { *to = MANAGER };
    0
}
static LISTED: Mutex<Vec<String>> = Mutex::new(vec![]);
unsafe extern "system" fn find_first(
    rm: usize,
    what: *const c_char,
    l: *mut usize,
    n: *mut usize,
    to: *mut c_char,
) -> i32 {
    assert_eq!((rm, unsafe { CStr::from_ptr(what) }), (MANAGER, c"USB?*INSTR"));
    let mut all: Vec<String> = ON.lock().unwrap().keys().map(|k| name_of(k)).collect();
    if all.is_empty() {
        return 0xBFFF_0011u32 as i32;
    }
    unsafe {
        (*l, *n) = (LIST, all.len());
        write_to(to, &all.remove(0));
    }
    *LISTED.lock().unwrap() = all;
    0
}
unsafe extern "system" fn find_next(l: usize, to: *mut c_char) -> i32 {
    assert_eq!(l, LIST);
    let mut all = LISTED.lock().unwrap();
    if all.is_empty() {
        return 0xBFFF_0011u32 as i32;
    }
    unsafe { write_to(to, &all.remove(0)) };
    0
}
unsafe extern "system" fn open(rm: usize, name: *const c_char, mode: usize, _ms: usize, to: *mut usize) -> i32 {
    assert_eq!((rm, mode), (MANAGER, 0));
    let name = unsafe { CStr::from_ptr(name) }.to_str().unwrap();
    let serial = name.split("::").nth(3).unwrap_or_default().to_string();
    if !ON.lock().unwrap().contains_key(&serial) {
        return 0xBFFF_0011u32 as i32;
    }
    let mut all = SESSIONS.lock().unwrap_or_else(|e| e.into_inner());
    all.push(Session {
        serial,
        ..Session::default()
    });
    unsafe { *to = FIRST + all.len() - 1 };
    0
}
unsafe extern "system" fn close(vi: usize) -> i32 {
    if vi >= FIRST {
        with(vi, |s| s.closed = true);
    }
    0
}
unsafe extern "system" fn set(vi: usize, what: usize, _to: usize) -> i32 {
    assert_eq!(what, 0x3FFF_001A);
    with(vi, |_| 0)
}
unsafe extern "system" fn write(vi: usize, from: *const u8, n: usize, sent: *mut usize) -> i32 {
    let line = String::from_utf8(unsafe { std::slice::from_raw_parts(from, n) }.to_vec()).unwrap();
    let serial = with(vi, |s| s.serial.clone());
    let answer = ON.lock().unwrap()[&serial].clone();
    let got = answer(line.strip_suffix('\n').expect("a line"));
    with(vi, |s| {
        s.upset += s.left.is_some() as u32;
        s.left = got;
    });
    unsafe { *sent = n };
    0
}
unsafe extern "system" fn read(vi: usize, to: *mut u8, room: usize, came: *mut usize) -> i32 {
    with(vi, |s| {
        let Some(left) = &mut s.left else {
            s.upset += 1;
            unsafe { *came = 0 };
            return 0xBFFF_0015u32 as i32;
        };
        let n = left.len().min(room);
        unsafe {
            std::ptr::copy_nonoverlapping(left.as_ptr(), to, n);
            *came = n;
        }
        left.drain(..n);
        if !left.is_empty() {
            return 0x3FFF_0006;
        }
        s.left = None;
        0
    })
}
unsafe extern "system" fn clear(vi: usize) -> i32 {
    with(vi, |s| {
        s.cleared += 1;
        s.left = None;
    });
    0
}
unsafe extern "system" fn describe(_vi: usize, _status: i32, to: *mut c_char) -> i32 {
    unsafe { write_to(to, "what it means\0") };
    0
}

pub(in crate::scope) fn find(name: &str) -> Option<*const c_void> {
    type U = *mut usize;
    type C = *mut c_char;
    macro_rules! at {
        ($f:expr, $($t:ty),+) => { $f as unsafe extern "system" fn($($t),+) -> i32 as *const c_void };
    }
    Some(match name {
        "viOpenDefaultRM" => at!(manager, U),
        "viFindRsrc" => at!(find_first, usize, *const c_char, U, U, C),
        "viFindNext" => at!(find_next, usize, C),
        "viOpen" => at!(open, usize, *const c_char, usize, usize, U),
        "viClose" => at!(close, usize),
        "viSetAttribute" => at!(set, usize, usize, usize),
        "viWrite" => at!(write, usize, *const u8, usize, U),
        "viRead" => at!(read, usize, *mut u8, usize, U),
        "viClear" => at!(clear, usize),
        "viStatusDesc" => at!(describe, usize, i32, C),
        _ => return None,
    })
}

/// (reads and questions out of turn, how often it was cleared) of all its sessions, every one of them closed.
fn turns(serial: &str) -> (u32, u32) {
    let all = SESSIONS.lock().unwrap_or_else(|e| e.into_inner());
    let of = all.iter().filter(|s| s.serial == serial);
    of.fold((0, 0), |a, s| {
        assert!(s.closed, "{serial} is left open");
        (a.0 + s.upset, a.1 + s.cleared)
    })
}

#[test]
fn each_maker_s_scope_is_read_over_usb_as_over_the_network() {
    for (serial, at) in on_usb() {
        // the same line by line, over the network and by either of its names on USB
        let logic: &[&str] = if serial.contains("Tek5") {
            &["D16", "D25"]
        } else {
            &["D0", "D9"]
        };
        let s = settled(&format!("scope:{at}")).unwrap().unwrap();
        assert_eq!(settled(&format!("scope:usb:{serial}")).unwrap().unwrap(), s, "{serial}");
        let r = req(logic, &["CH1", "CH2"], s.samples);
        let want = take(&at, &r).unwrap();
        let resource = name_of(serial);
        for from in [format!("usb:{serial}"), resource.trim_end_matches('\0').to_string()] {
            let got = take(&from, &r).unwrap();
            assert_eq!((got.tick_hz, got.samples), (want.tick_hz, want.samples), "{from}");
            for (a, b) in got.channels.iter().zip(&want.channels) {
                assert!(values(a) == values(b), "{from}");
            }
        }
        // nothing was read past an answer's end, but where a question had none; that was cleared
        let (upset, cleared) = turns(serial);
        assert_eq!(upset, cleared, "{serial}");
    }
}

#[test]
fn a_scope_on_usb_is_listed_by_its_serial_number_and_one_that_is_not_there_said() {
    plug("LISTED/1", |_| None);
    let all = Scope.list().unwrap();
    let one = all.iter().find(|f| f.source == "scope:usb:LISTED/1").unwrap();
    assert_eq!(one.label, "an instrument on USB, 1AB1:04CE LISTED/1");
    let why = |a: &str| take(a, &req(&["D0"], &[], 10)).err().unwrap().to_string();
    assert!(why("usb:NONE").contains("no instrument NONE found on USB"));
    assert!(why("USB0::1::2::NONE::INSTR").contains("it is not there"));
    assert!(why("TCPIP0::10.0.0.1::5025::SOCKET").contains("scope:10.0.0.1:5025"));
}

#[cfg(target_os = "linux")]
#[test]
fn the_kernel_s_files_are_listed_with_what_their_devices_say() {
    let d = std::env::temp_dir().join(format!("wireskein-usbtmc-{}", std::process::id()));
    let (class, device) = (d.join("class/usbtmc0"), d.join("devices/1-2"));
    std::fs::create_dir_all(&class).unwrap();
    std::fs::create_dir_all(device.join("1-2:1.0")).unwrap();
    for (f, s) in [
        ("manufacturer", "RIGOL TECHNOLOGIES"),
        ("product", "DS1000Z"),
        ("serial", "DS1ZA1"),
    ] {
        std::fs::write(device.join(f), format!("{s}\n")).unwrap();
    }
    std::os::unix::fs::symlink(device.join("1-2:1.0"), class.join("device")).unwrap();
    let all = message::kernel::there(&d.join("class"));
    std::fs::remove_dir_all(&d).unwrap();
    assert_eq!(
        all,
        [message::There {
            at: "/dev/usbtmc0".into(),
            serial: "DS1ZA1".into(),
            what: "RIGOL TECHNOLOGIES DS1000Z".into(),
        }]
    );
}
