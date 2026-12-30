//! A maker's library the user installed, loaded as the program runs: WireSkein ships none, and is there without them.

use libloading::Library;
use std::ffi::c_void;
use std::path::PathBuf;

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
        got.ok()
    })
}
