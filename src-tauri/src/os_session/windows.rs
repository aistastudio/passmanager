use tauri::{AppHandle, Manager, Runtime};
use windows::Win32::Foundation::{HANDLE, HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::System::Power::{
    HPOWERNOTIFY, RegisterSuspendResumeNotification, UnregisterSuspendResumeNotification,
};
use windows::Win32::System::RemoteDesktop::{
    NOTIFY_FOR_THIS_SESSION, WTSRegisterSessionNotification, WTSUnRegisterSessionNotification,
};
use windows::Win32::UI::Shell::{DefSubclassProc, RemoveWindowSubclass, SetWindowSubclass};
use windows::Win32::UI::WindowsAndMessaging::{
    DEVICE_NOTIFY_WINDOW_HANDLE, PBT_APMRESUMEAUTOMATIC, PBT_APMRESUMECRITICAL,
    PBT_APMRESUMESUSPEND, PBT_APMSUSPEND, WM_NCDESTROY, WM_POWERBROADCAST, WM_WTSSESSION_CHANGE,
    WTS_SESSION_LOCK, WTS_SESSION_UNLOCK,
};

use super::{Observer, Source};

const SUBCLASS_ID: usize = 1;

struct Registration {
    observer: Observer,
    power: Option<HPOWERNOTIFY>,
}

unsafe extern "system" fn window_event(
    hwnd: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
    id: usize,
    data: usize,
) -> LRESULT {
    // The setup thread owns the subclass and frees its context on destruction.
    let notification = match (message, wparam.0 as u32) {
        (WM_WTSSESSION_CHANGE, WTS_SESSION_LOCK) => Some((Source::Screen, true)),
        (WM_WTSSESSION_CHANGE, WTS_SESSION_UNLOCK) => Some((Source::Screen, false)),
        (WM_POWERBROADCAST, PBT_APMSUSPEND) => Some((Source::Sleep, true)),
        (
            WM_POWERBROADCAST,
            PBT_APMRESUMEAUTOMATIC | PBT_APMRESUMESUSPEND | PBT_APMRESUMECRITICAL,
        ) => Some((Source::Sleep, false)),
        _ => None,
    };
    if let Some((source, inactive)) = notification {
        let registration = unsafe { &*(data as *const Registration) };
        (registration.observer)(source, inactive);
    }
    if message == WM_NCDESTROY {
        unsafe {
            let _ = RemoveWindowSubclass(hwnd, Some(window_event), id);
            let registration = Box::from_raw(data as *mut Registration);
            if let Some(power) = registration.power {
                let _ = UnregisterSuspendResumeNotification(power);
            }
            let _ = WTSUnRegisterSessionNotification(hwnd);
        }
    }
    unsafe { DefSubclassProc(hwnd, message, wparam, lparam) }
}

pub(super) fn install<R: Runtime>(app: &AppHandle<R>, observer: Observer) -> bool {
    let Some(hwnd) = app
        .get_webview_window("main")
        .and_then(|window| window.hwnd().ok())
    else {
        eprintln!("Passmanager: could not find the Windows session observer window");
        return false;
    };
    let hwnd = HWND(hwnd.0);
    // setup runs on the window thread, as required by SetWindowSubclass.
    unsafe {
        let data = Box::into_raw(Box::new(Registration {
            observer,
            power: None,
        }));
        if !SetWindowSubclass(hwnd, Some(window_event), SUBCLASS_ID, data as usize).as_bool() {
            drop(Box::from_raw(data));
            eprintln!("Passmanager: could not install Windows session observer");
            return false;
        }
        let session = WTSRegisterSessionNotification(hwnd, NOTIFY_FOR_THIS_SESSION);
        if let Err(error) = &session {
            eprintln!("Passmanager: could not register Windows session notifications: {error}");
        }
        // Explicit registration also receives suspend/resume on Modern Standby.
        match RegisterSuspendResumeNotification(HANDLE(hwnd.0), DEVICE_NOTIFY_WINDOW_HANDLE) {
            Ok(power) => {
                (*data).power = Some(power);
                session.is_ok()
            }
            Err(error) => {
                eprintln!("Passmanager: could not register Windows suspend notifications: {error}");
                false
            }
        }
    }
}
