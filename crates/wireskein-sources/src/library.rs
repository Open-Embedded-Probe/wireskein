//! A maker's library the user installed, loaded as the program runs: WireSkein ships none, and is there without them.

use libloading::Library;
use std::cell::RefCell;
use std::ffi::c_void;
use std::path::PathBuf;
use wireskein_capture::talk;

/// Where its functions are found: the library, or (tests) a stand-in's.
pub(crate) enum Of {
    Library(Library),
    #[cfg(test)]
    StandIn(fn(&str) -> Option<*const c_void>),
}

impl Of {
    /// A function's address.
    pub(crate) fn at(&self, name: &str) -> Option<*const c_void> {
        let at = match self {
            // SAFETY: only the address is taken
            Of::Library(l) => unsafe { l.get::<*const c_void>(name.as_bytes()) }.ok().map(|s| *s),
            #[cfg(test)]
            Of::StandIn(find) => find(name),
        };
        at.filter(|p| !p.is_null())
    }
}

/// The first of these files there is that loads; a name without a directory is the system's to find. `beside`: one it
/// needs, taken from its own directory where it is there.
pub(crate) fn load(files: Vec<PathBuf>, beside: Option<&str>) -> Option<Library> {
    files.into_iter().find_map(|p| {
        if p.is_absolute() && !p.exists() {
            talk::fact("library", &format!("{}: not there", p.display()));
            return None;
        }
        // SAFETY: the maker's library, as the user installed it
        #[cfg(windows)]
        let got = unsafe {
            use libloading::os::windows as w;
            // (what it needs is looked for in its directory)
            let _ = beside;
            let how = if p.is_absolute() {
                w::LOAD_WITH_ALTERED_SEARCH_PATH
            } else {
                0
            };
            w::Library::load_with_flags(&p, how).map(Library::from)
        };
        #[cfg(not(windows))]
        let got = unsafe {
            // (found by its name once it is loaded, and kept so)
            if let Some(b) = beside.filter(|_| p.is_absolute())
                && let Ok(l) = Library::new(p.with_file_name(libloading::library_filename(b)))
            {
                std::mem::forget(l);
            }
            Library::new(&p)
        };
        match &got {
            Ok(_) => talk::fact("library", &format!("{}: loaded", p.display())),
            Err(e) => talk::fact("library", &format!("{}: {}", p.display(), why(e))),
        }
        got.ok()
    })
}

/// (a system's own words are in what it was caused by)
fn why(e: &libloading::Error) -> String {
    match std::error::Error::source(e) {
        Some(s) => format!("{e}: {s}"),
        None => e.to_string(),
    }
}

/// What a function was called with, kept for a report (`talk::call`) once it has answered: each number as it was, and
/// what it wrote where a number was to go.
#[derive(Default)]
pub(crate) struct Args(RefCell<Vec<Box<dyn Fn() -> String>>>);

impl Args {
    pub(crate) fn put<T, A: Arg<T>>(&self, a: A) -> T {
        let (v, shown) = a.arg();
        self.0.borrow_mut().push(shown);
        v
    }
    /// # Safety
    /// What the arguments point to is there still: in the statement of the call itself.
    pub(crate) unsafe fn called<R: std::fmt::Display>(&self, of: &str, name: &str, gave: R) -> R {
        let all: Vec<String> = self.0.borrow().iter().map(|f| f()).collect();
        talk::call(of, &format!("{name}({}) = {gave}", all.join(", ")));
        gave
    }
}

/// What a function's argument of the type T is given as, and how that is shown after the call.
pub(crate) trait Arg<T> {
    fn arg(self) -> (T, Box<dyn Fn() -> String>);
}

/// A number, or what is made of them, that a function writes.
pub(crate) trait Shown: Copy + 'static {
    fn shown(self) -> String;
}

macro_rules! numbers {
    ($($t:ty),*) => {$(
        impl Shown for $t {
            fn shown(self) -> String {
                self.to_string()
            }
        }
        impl Arg<$t> for $t {
            fn arg(self) -> ($t, Box<dyn Fn() -> String>) {
                (self, Box::new(move || self.to_string()))
            }
        }
    )*};
}
numbers!(u8, i16, u16, i32, u32, i64, u64, usize, f32, f64);

impl<T: Shown> Arg<*mut T> for &mut T {
    fn arg(self) -> (*mut T, Box<dyn Fn() -> String>) {
        let at: *mut T = self;
        // SAFETY: shown in the statement of the call (`Args::called`), in which it is borrowed
        (at, Box::new(move || format!("->{}", unsafe { at.read() }.shown())))
    }
}

fn pointer(null: bool) -> Box<dyn Fn() -> String> {
    Box::new(move || if null { "null" } else { "ptr" }.into())
}
impl<T> Arg<*mut T> for *mut T {
    fn arg(self) -> (*mut T, Box<dyn Fn() -> String>) {
        (self, pointer(self.is_null()))
    }
}
impl<T> Arg<*const T> for *const T {
    fn arg(self) -> (*const T, Box<dyn Fn() -> String>) {
        (self, pointer(self.is_null()))
    }
}
impl<T> Arg<*const T> for &T {
    fn arg(self) -> (*const T, Box<dyn Fn() -> String>) {
        (self, pointer(false))
    }
}

/// A function given to the library: its type, one of its own.
macro_rules! given {
    ($t:ty) => {
        impl crate::library::Arg<$t> for $t {
            fn arg(self) -> ($t, Box<dyn Fn() -> String>) {
                (self, Box::new(|| "fn".into()))
            }
        }
    };
}
pub(crate) use given;

/// Words the library wrote, for a report.
pub(crate) fn wrote(of: &str, text: &str) {
    talk::call(of, &format!("  it says {text:?}"));
}

/// Samples the library wrote, for a report: `what` they are, and as they were.
pub(crate) fn samples<T: Shown>(of: &str, what: &str, v: &[T]) {
    talk::note(of, &format!("{what}: {} of {} bytes", v.len(), size_of::<T>()));
    // SAFETY: numbers, read as the bytes they are
    let b = unsafe { std::slice::from_raw_parts(v.as_ptr().cast::<u8>(), size_of_val(v)) };
    talk::came(of, b);
}
