//! Ctrl-C during a capture (bench/notes/2026-11-24-rust-plan.ja.md §91): the first stops it as the app's stop does -
//! a stream ends there, what was taken is put together and written, its files on disk removed - and the default is
//! put back, so a second ends the program at once. Unix: SIGINT (SA_RESETHAND). Windows: the console's control
//! handler (removed once it has run). Elsewhere nothing: Ctrl-C ends the program as before.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicPtr, Ordering};

/// The flag the first Ctrl-C sets (a capture's `Ctl::stop_flag`), as a pointer a signal handler may read.
static FLAG: AtomicPtr<AtomicBool> = AtomicPtr::new(std::ptr::null_mut());

/// Whether a Ctrl-C has set it.
static HEARD: AtomicBool = AtomicBool::new(false);

fn heard() {
    let p = FLAG.load(Ordering::SeqCst);
    if !p.is_null() {
        // SAFETY: the pointer is an Arc's, leaked by `stop_on_ctrl_c` and never freed
        unsafe { (*p).store(true, Ordering::SeqCst) };
    }
    HEARD.store(true, Ordering::SeqCst);
}

/// From now on the first Ctrl-C sets `flag` (the capture's stop), a second ends the program.
pub fn stop_on_ctrl_c(flag: Arc<AtomicBool>) {
    let old = FLAG.swap(Arc::into_raw(flag) as *mut AtomicBool, Ordering::SeqCst);
    let _ = old; // a flag set before stays leaked: the program sets one or two
    install();
}

/// Whether a Ctrl-C was heard.
pub fn was_heard() -> bool {
    HEARD.load(Ordering::SeqCst)
}

#[cfg(unix)]
extern "C" fn on_sigint(_: libc::c_int) {
    heard();
}

#[cfg(unix)]
fn install() {
    // SAFETY: a zeroed sigaction with its handler and flags set, the handler only stores to atomics
    unsafe {
        let mut sa: libc::sigaction = std::mem::zeroed();
        sa.sa_sigaction = on_sigint as *const () as libc::sighandler_t;
        sa.sa_flags = libc::SA_RESETHAND | libc::SA_RESTART;
        libc::sigemptyset(&mut sa.sa_mask);
        libc::sigaction(libc::SIGINT, &sa, std::ptr::null_mut());
    }
}

#[cfg(windows)]
unsafe extern "system" fn on_ctrl(kind: u32) -> windows_sys::core::BOOL {
    use windows_sys::Win32::System::Console::{CTRL_BREAK_EVENT, CTRL_C_EVENT, SetConsoleCtrlHandler};
    if kind == CTRL_C_EVENT || kind == CTRL_BREAK_EVENT {
        heard();
        // the next one ends the program
        // SAFETY: removes this handler, a function of this program
        unsafe { SetConsoleCtrlHandler(Some(on_ctrl), 0) };
        return 1;
    }
    0
}

#[cfg(windows)]
fn install() {
    use windows_sys::Win32::System::Console::SetConsoleCtrlHandler;
    // SAFETY: adds a handler that only stores to atomics and removes itself
    unsafe { SetConsoleCtrlHandler(Some(on_ctrl), 1) };
}

#[cfg(not(any(unix, windows)))]
fn install() {}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_first_ctrl_c_sets_the_capture_s_stop() {
        let flag = Arc::new(AtomicBool::new(false));
        stop_on_ctrl_c(flag.clone());
        assert!(!flag.load(Ordering::SeqCst));
        heard();
        assert!(flag.load(Ordering::SeqCst));
        assert!(was_heard());
    }
}
