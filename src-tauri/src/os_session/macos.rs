use std::sync::OnceLock;

use super::{Observer, Source};

static OBSERVER: OnceLock<Observer> = OnceLock::new();

type Callback = extern "C" fn(u8, bool);

unsafe extern "C" {
    fn passmanager_observe_session(callback: Callback);
}

extern "C" fn notify(source: u8, inactive: bool) {
    let source = match source {
        1 => Source::Screen,
        2 => Source::Session,
        4 => Source::Sleep,
        _ => return,
    };
    if let Some(observer) = OBSERVER.get() {
        observer(source, inactive);
    }
}

pub(super) fn install(observer: Observer) {
    if OBSERVER.set(observer).is_ok() {
        // Runs during setup on the main thread. The observer lives with the app.
        unsafe { passmanager_observe_session(notify) };
    }
}
