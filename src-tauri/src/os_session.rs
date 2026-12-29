//! Native session events close IPC and browser access before the webview responds.

use serde::{Deserialize, Serialize};
use std::sync::Mutex;
use std::time::Duration;
use tauri::{AppHandle, Emitter, Manager, Runtime, State};
use tokio::sync::watch;
use uuid::Uuid;
use zeroize::Zeroize;

use crate::{
    AppState,
    error::{AppError, AppResult},
};

#[cfg(target_os = "macos")]
mod macos;
#[cfg(target_os = "windows")]
mod windows;

const EVENT: &str = "os-session-changed";
const EDITOR_HANDOFF: Duration = Duration::from_millis(150);

#[derive(Clone, Copy)]
#[repr(u8)]
enum Source {
    Screen = 1,
    #[cfg(any(target_os = "macos", target_os = "windows", test))]
    Session = 2,
    Sleep = 4,
}

type Observer = Box<dyn Fn(Source, bool) + Send + Sync>;

#[derive(Clone, Copy, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Status {
    epoch: u64,
    revision: u64,
    blocked: bool,
    sealed: bool,
    failed: bool,
    needs_ack: bool,
    monitoring_failed: bool,
}

struct Transition {
    sources: u8,
    awaiting_webview: bool,
    status: Status,
}

impl Default for Transition {
    fn default() -> Self {
        Self {
            sources: 0,
            awaiting_webview: false,
            status: Status {
                epoch: 0,
                revision: 0,
                blocked: false,
                sealed: true,
                failed: false,
                needs_ack: false,
                monitoring_failed: false,
            },
        }
    }
}

impl Transition {
    fn update(&mut self) {
        self.status.needs_ack = self.sources == 0 && self.status.sealed && self.awaiting_webview;
        self.status.blocked = self.sources != 0 || !self.status.sealed || self.awaiting_webview;
        self.status.revision += 1;
    }
}

#[derive(Default)]
pub(crate) struct SessionLock {
    transition: Mutex<Transition>,
    sealing: Mutex<()>,
    invalidation: watch::Sender<u64>,
}

impl SessionLock {
    pub(crate) fn status(&self) -> Status {
        self.transition
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .status
    }

    pub(crate) fn blocked(&self) -> bool {
        self.status().blocked
    }

    pub(crate) fn active_epoch(&self) -> AppResult<u64> {
        let status = self.status();
        if status.blocked {
            return Err(AppError::locked());
        }
        Ok(status.epoch)
    }

    pub(crate) fn check(&self, epoch: u64) -> AppResult<()> {
        if self.active_epoch()? != epoch {
            return Err(AppError::locked());
        }
        Ok(())
    }

    pub(crate) fn subscribe(&self) -> (Option<u64>, watch::Receiver<u64>) {
        let transition = self.transition.lock().unwrap_or_else(|e| e.into_inner());
        let epoch = (!transition.status.blocked).then_some(transition.status.epoch);
        (epoch, self.invalidation.subscribe())
    }

    fn observe(&self, source: Source, inactive: bool) -> (Status, bool) {
        let mut transition = self.transition.lock().unwrap_or_else(|e| e.into_inner());
        let was_active = transition.sources == 0;
        if inactive {
            transition.sources |= source as u8;
        } else {
            transition.sources &= !(source as u8);
        }
        // Some systems report only the wake. Seal the old session even when
        // the application never received an earlier suspend notification.
        let missed_suspend =
            !inactive && matches!(source, Source::Sleep) && !transition.status.blocked;
        let started = (inactive || missed_suspend) && was_active && transition.status.sealed;
        if started {
            transition.status.epoch += 1;
            transition.status.sealed = false;
            transition.status.failed = false;
            transition.awaiting_webview = true;
        }
        transition.update();
        if started {
            self.invalidation.send_replace(transition.status.epoch);
        }
        (transition.status, started)
    }

    fn complete(&self, epoch: u64, sealed: bool) -> Status {
        let mut transition = self.transition.lock().unwrap_or_else(|e| e.into_inner());
        if transition.status.epoch == epoch && !transition.status.sealed {
            transition.status.sealed = sealed;
            transition.status.failed = !sealed;
            transition.update();
        }
        transition.status
    }

    fn acknowledge(&self, epoch: u64) -> Status {
        let mut transition = self.transition.lock().unwrap_or_else(|e| e.into_inner());
        if transition.status.epoch == epoch && transition.status.needs_ack {
            transition.awaiting_webview = false;
            transition.update();
        }
        transition.status
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct EditorHandoff {
    pub id: String,
    pub session: Uuid,
    pub sequence: u64,
    pub text: Option<String>,
}

impl Drop for EditorHandoff {
    fn drop(&mut self) {
        self.text.zeroize();
    }
}

enum SealRequest {
    Webview(Option<EditorHandoff>),
    Timeout,
}

fn seal(state: &AppState, epoch: u64, request: SealRequest) -> Status {
    let _sealing = state
        .os_session
        .sealing
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    let status = state.os_session.status();
    if status.sealed || status.epoch != epoch {
        return status;
    }
    let editor = match request {
        SealRequest::Webview(editor) => editor,
        // A failed handoff can contain a newer draft than the stored checkpoint.
        // Keep access closed so the webview can retry that handoff.
        SealRequest::Timeout if status.failed => return status,
        SealRequest::Timeout => None,
    };
    let result = state.registry().seal_for_os(editor.as_ref().map(|editor| {
        (
            editor.id.as_str(),
            editor.session,
            editor.sequence,
            editor.text.as_deref(),
        )
    }));
    if result.is_ok() {
        state.browser.cancel();
        state.cancel_biometric(None);
    }
    state.os_session.complete(epoch, result.is_ok())
}

pub(crate) fn guard<R: Runtime>(
    handle: impl Fn(tauri::ipc::Invoke<R>) -> bool + Send + Sync + 'static,
) -> impl Fn(tauri::ipc::Invoke<R>) -> bool + Send + Sync + 'static {
    move |invoke| {
        if !matches!(
            invoke.message.command(),
            "os_session_status" | "os_session_seal"
        ) && invoke
            .message
            .webview_ref()
            .try_state::<AppState>()
            .is_some_and(|state| state.os_session_blocked())
        {
            invoke.resolver.reject(AppError::locked());
            return true;
        }
        handle(invoke)
    }
}

#[tauri::command]
pub(crate) fn os_session_status(state: State<'_, AppState>, observed_epoch: Option<u64>) -> Status {
    match observed_epoch {
        Some(epoch) => state.os_session.acknowledge(epoch),
        None => state.os_session.status(),
    }
}

#[tauri::command(async)]
pub(crate) fn os_session_seal<R: Runtime>(
    app: AppHandle<R>,
    state: State<'_, AppState>,
    epoch: u64,
    editor: Option<EditorHandoff>,
) -> Status {
    let status = seal(&state, epoch, SealRequest::Webview(editor));
    let _ = app.emit(EVENT, status);
    status
}

fn observe<R: Runtime>(app: &AppHandle<R>, source: Source, inactive: bool) {
    let state = app.state::<AppState>();
    let (status, started) = state.os_session.observe(source, inactive);
    let _ = app.emit(EVENT, status);
    if started {
        let app = app.clone();
        tauri::async_runtime::spawn(async move {
            // Cancel biometrics without blocking the native event thread.
            let handle = app.clone();
            tauri::async_runtime::spawn_blocking(move || {
                let state = handle.state::<AppState>();
                if state.os_session.status().epoch == status.epoch && state.os_session.blocked() {
                    state.cancel_biometric(None);
                }
            });
            // A responsive webview may submit the last keystrokes. The native
            // fallback protects the checkpoint even if JavaScript never runs.
            tokio::time::sleep(EDITOR_HANDOFF).await;
            tauri::async_runtime::spawn_blocking(move || {
                let status = seal(&app.state::<AppState>(), status.epoch, SealRequest::Timeout);
                let _ = app.emit(EVENT, status);
            });
        });
    }
}

#[cfg(test)]
pub(crate) fn simulate_screen_lock<R: Runtime>(app: &AppHandle<R>, locked: bool) {
    observe(app, Source::Screen, locked);
}

pub(crate) fn install<R: Runtime>(app: &AppHandle<R>) {
    let handle = app.clone();
    let observer: Observer = Box::new(move |source, inactive| observe(&handle, source, inactive));
    #[cfg(target_os = "macos")]
    macos::install(observer);
    #[cfg(target_os = "windows")]
    if !windows::install(app, observer) {
        let state = app.state::<AppState>();
        let mut transition = state
            .os_session
            .transition
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        transition.status.monitoring_failed = true;
        transition.update();
    }
    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    drop(observer);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{vault, with_handlers};
    use serde_json::{Value, json};
    use tauri::WebviewWindow;
    use tauri::ipc::{CallbackFn, InvokeBody};
    use tauri::test::{INVOKE_KEY, MockRuntime, mock_builder};
    use tauri::webview::InvokeRequest;

    fn call(
        window: &WebviewWindow<MockRuntime>,
        command: &str,
        body: Value,
    ) -> Result<Value, Value> {
        #[cfg(not(target_os = "windows"))]
        let origin = "tauri://localhost";
        #[cfg(target_os = "windows")]
        let origin = "http://tauri.localhost";
        tauri::test::get_ipc_response(
            window,
            InvokeRequest {
                cmd: command.into(),
                callback: CallbackFn(0),
                error: CallbackFn(1),
                url: origin.parse().unwrap(),
                body: InvokeBody::Json(body),
                headers: Default::default(),
                invoke_key: INVOKE_KEY.into(),
            },
        )
        .map(|body| body.deserialize().unwrap())
    }

    #[test]
    fn wake_without_suspend_still_invalidates_access() {
        let session = SessionLock::default();
        let epoch = session.active_epoch().unwrap();
        let (wake, started) = session.observe(Source::Sleep, false);
        assert!(started && wake.blocked && !wake.sealed);
        assert!(!session.observe(Source::Sleep, false).1);
        assert!(session.complete(wake.epoch, true).needs_ack);
        assert!(!session.acknowledge(wake.epoch).blocked);
        assert!(session.check(epoch).is_err());
    }

    #[test]
    fn reconnect_does_not_clear_a_screen_lock() {
        let session = SessionLock::default();
        let (disconnected, started) = session.observe(Source::Session, true);
        assert!(started && disconnected.blocked);
        assert!(!session.observe(Source::Screen, true).1);
        assert!(session.complete(disconnected.epoch, true).blocked);
        let (reconnected, started) = session.observe(Source::Session, false);
        assert!(!started && reconnected.blocked && !reconnected.needs_ack);
        assert!(session.observe(Source::Screen, false).0.needs_ack);
        assert!(!session.acknowledge(disconnected.epoch).blocked);
    }

    #[test]
    fn os_session_worker_completes_after_resume_without_webview_handoff() {
        let app = with_handlers(mock_builder())
            .manage(AppState::new(vault::Registry::default(), None))
            .build(tauri::test::mock_context(tauri::test::noop_assets()))
            .unwrap();
        let state = app.state::<AppState>();
        observe(app.handle(), Source::Sleep, true);
        observe(app.handle(), Source::Sleep, false);
        assert!(state.os_session.blocked());

        let deadline = std::time::Instant::now() + Duration::from_secs(3);
        while !state.os_session.status().sealed && std::time::Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(10));
        }
        let sealed = state.os_session.status();
        assert!(sealed.blocked && sealed.sealed && sealed.needs_ack);
        assert!(!state.os_session.acknowledge(sealed.epoch).blocked);
    }

    #[test]
    fn os_session_closes_ipc_immediately_and_wake_does_not_skip_sealing() {
        let app = with_handlers(mock_builder())
            .manage(AppState::new(vault::Registry::default(), None))
            .build(tauri::test::mock_context(tauri::test::noop_assets()))
            .unwrap();
        let window = tauri::WebviewWindowBuilder::new(&app, "main", Default::default())
            .build()
            .unwrap();
        let state = app.state::<AppState>();
        let before = state.os_session.active_epoch().unwrap();
        let (asleep, started) = state.os_session.observe(Source::Sleep, true);
        assert!(started && asleep.blocked && !asleep.sealed);
        assert_eq!(
            call(&window, "list_vaults", json!({})).unwrap_err()["code"],
            "locked"
        );
        assert_eq!(
            call(&window, "os_session_status", json!({})).unwrap()["epoch"],
            asleep.epoch
        );
        assert!(!state.os_session.observe(Source::Screen, true).1);
        assert!(state.os_session.observe(Source::Sleep, false).0.blocked);
        assert!(state.os_session.observe(Source::Screen, false).0.blocked);
        assert_eq!(
            call(&window, "list_vaults", json!({})).unwrap_err()["code"],
            "locked"
        );
        let sealed = call(&window, "os_session_seal", json!({"epoch": asleep.epoch})).unwrap();
        assert_eq!(sealed["sealed"], true);
        assert_eq!(sealed["blocked"], true);
        assert_eq!(sealed["needsAck"], true);
        assert_eq!(
            call(&window, "list_vaults", json!({})).unwrap_err()["code"],
            "locked"
        );
        let resumed = call(
            &window,
            "os_session_status",
            json!({"observedEpoch": asleep.epoch}),
        )
        .unwrap();
        assert_eq!(resumed["blocked"], false);
        assert!(state.os_session.check(before).is_err());
        assert!(call(&window, "list_vaults", json!({})).is_ok());

        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("vault.kdbx");
        let credentials = json!({"path": path, "password": "test-password", "name": "Example"});
        let mut delayed = credentials.clone();
        delayed["osEpoch"] = json!(before);
        assert_eq!(
            call(&window, "create_vault", delayed).unwrap_err()["code"],
            "locked"
        );
        assert!(!path.exists());
        let mut current = credentials;
        current["osEpoch"] = json!(asleep.epoch);
        let created = call(&window, "create_vault", current).unwrap();
        let id = &created["vault"]["id"];
        call(&window, "lock_vault", json!({"id": id})).unwrap();
        let delayed = json!({"id": id, "password": "test-password", "osEpoch": before});
        assert_eq!(
            call(&window, "unlock_vault", delayed).unwrap_err()["code"],
            "locked"
        );
        let current = json!({"id": id, "password": "test-password", "osEpoch": asleep.epoch});
        assert_eq!(
            call(&window, "unlock_vault", current).unwrap()["vault"]["locked"],
            false
        );
    }

    #[test]
    fn os_session_recovery_retains_dirty_database_and_newest_valid_editor() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("vault.kdbx");
        let recovery = directory.path().join("recovery");
        let password = "test-password";
        let mut db = keepass::db::Database::new();
        db.config.kdf_config = keepass::config::KdfConfig::Aes { rounds: 5 };
        let mut file = std::fs::File::create(&path).unwrap();
        db.save(
            &mut file,
            keepass::DatabaseKey::new().with_password(password),
        )
        .unwrap();
        drop(file);
        let mut registry = vault::Registry::with_recovery(recovery.clone());
        let id = registry.add(&path).unwrap().id;
        registry
            .install(&id, vault::open_file(&path, password).unwrap())
            .unwrap();
        let snapshot = registry.snapshot(&id).unwrap();
        registry
            .mutate(&id, None, |registry| {
                registry.create_group(&id, &snapshot.root.id, "unsaved group")
            })
            .unwrap();
        registry
            .checkpoint_editor(
                &id,
                snapshot.editor_session,
                4,
                Some("last checkpoint".to_owned().into()),
            )
            .unwrap();
        let state = AppState::new(registry, None);

        let (status, _) = state.os_session.observe(Source::Screen, true);
        // Model a failed seal of the newer handoff while the older checkpoint
        // is still usable. The worker must leave the session closed for retry.
        assert!(state.os_session.complete(status.epoch, false).failed);
        let fallback = seal(&state, status.epoch, SealRequest::Timeout);
        assert!(fallback.blocked && fallback.failed && !fallback.sealed);
        let latest = EditorHandoff {
            id: id.clone(),
            session: snapshot.editor_session,
            sequence: 5,
            text: Some("latest webview edit".into()),
        };
        let sealed = seal(&state, status.epoch, SealRequest::Webview(Some(latest)));
        assert!(sealed.blocked && sealed.sealed);
        assert!(state.registry().snapshot(&id).is_err());
        assert!(state.os_session.observe(Source::Screen, false).0.needs_ack);
        assert!(!state.os_session.acknowledge(status.epoch).blocked);
        let stale = EditorHandoff {
            id: id.clone(),
            session: snapshot.editor_session,
            sequence: 6,
            text: Some("stale handoff".into()),
        };
        seal(&state, status.epoch, SealRequest::Webview(Some(stale)));
        drop(state);

        let mut registry = vault::Registry::with_recovery(recovery);
        assert!(registry.add(&path).unwrap().locked);
        let (generation, _, draft) = registry.begin_unlock(&id).unwrap();
        let snapshot = registry
            .finish_unlock(&id, generation, draft.unwrap().decrypt(password).unwrap())
            .unwrap();
        assert!(snapshot.vault.dirty);
        assert_eq!(snapshot.root.children[0].name, "unsaved group");
        assert_eq!(
            snapshot.editor_draft.as_deref(),
            Some("latest webview edit")
        );

        registry
            .checkpoint_editor(
                &id,
                snapshot.editor_session,
                2,
                Some("new checkpoint".to_owned().into()),
            )
            .unwrap();
        let state = AppState::new(registry, None);
        let (status, _) = state.os_session.observe(Source::Sleep, true);
        // No JavaScript responds this time.
        assert!(seal(&state, status.epoch, SealRequest::Timeout).sealed);
        let (_, _, draft) = state.registry().begin_unlock(&id).unwrap();
        assert_eq!(
            draft.unwrap().decrypt(password).unwrap().1.as_deref(),
            Some("new checkpoint")
        );
    }
}
