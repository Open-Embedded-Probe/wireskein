//! macOS: the files the Finder (or `open -a`) asks the app to open, at the start or while it runs, come as open
//! events (`application:openURLs:`), not on the command line. winit registers no application delegate of its own
//! (its docs, "Custom NSApplicationDelegate"), so the app sets one that puts the files in the inbox (`single`), as a
//! later start's are; it is set after the event loop is made (winit's NSApplication then) and before it runs, so
//! the files of the start are not missed. The event loop is run as eframe's `run_native` runs it (on demand).

use crate::single::{Ask, Inbox};
use objc2::rc::Retained;
use objc2::runtime::ProtocolObject;
use objc2::{ClassType, DeclaredClass, declare_class, msg_send_id, mutability};
use objc2_app_kit::{NSApplication, NSApplicationDelegate};
use objc2_foundation::{MainThreadMarker, NSArray, NSObject, NSObjectProtocol, NSURL};
use winit::platform::run_on_demand::EventLoopExtRunOnDemand as _;

pub struct Ivars {
    inbox: Inbox,
}

declare_class!(
    struct Delegate;

    unsafe impl ClassType for Delegate {
        type Super = NSObject;
        type Mutability = mutability::MainThreadOnly;
        const NAME: &'static str = "WireSkeinAppDelegate";
    }

    impl DeclaredClass for Delegate {
        type Ivars = Ivars;
    }

    unsafe impl NSObjectProtocol for Delegate {}

    unsafe impl NSApplicationDelegate for Delegate {
        #[method(application:openURLs:)]
        fn application_open_urls(&self, _application: &NSApplication, urls: &NSArray<NSURL>) {
            let paths: Vec<String> = urls
                .iter()
                // SAFETY: plain getters of an NSURL
                .filter(|u| unsafe { u.isFileURL() })
                .filter_map(|u| unsafe { u.path() })
                .map(|p| p.to_string())
                .collect();
            if !paths.is_empty() {
                self.ivars().inbox.push(Ask { paths, part: 0 });
            }
        }
    }
);

impl Delegate {
    fn new(mtm: MainThreadMarker, inbox: Inbox) -> Retained<Self> {
        let this = mtm.alloc().set_ivars(Ivars { inbox });
        // SAFETY: NSObject's init on a freshly allocated object
        unsafe { msg_send_id![super(this), init] }
    }
}

/// eframe's app on an event loop made here, with the delegate that takes the open events into `inbox`.
pub fn run(name: &str, opts: eframe::NativeOptions, creator: eframe::AppCreator<'_>, inbox: Inbox) -> eframe::Result {
    let mut event_loop = winit::event_loop::EventLoop::<eframe::UserEvent>::with_user_event().build()?;
    // (sharedApplication only after the event loop is made: winit's own NSApplication)
    let delegate = MainThreadMarker::new().map(|mtm| {
        let d = Delegate::new(mtm, inbox);
        NSApplication::sharedApplication(mtm).setDelegate(Some(ProtocolObject::from_ref(&*d)));
        d
    });
    let mut app = eframe::create_native(name, opts, creator, &event_loop);
    let r = event_loop.run_app_on_demand(&mut app).map_err(eframe::Error::from);
    // the application holds its delegate weakly: kept until here
    drop(delegate);
    r
}
