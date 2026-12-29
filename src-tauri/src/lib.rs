mod backups;
mod browser;
pub mod commands;
pub mod dto;
pub mod error;
pub mod fsutil;
mod os_session;
pub mod password;
mod recovery;
pub mod store;
pub mod sync;
pub mod totp;
mod touch_id;
mod updates;
pub mod vault;
mod wallet;

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};

use tauri::{Emitter, Manager};

use sync::credentials::{CredentialStore, KeyringStore, MemoryStore};
use sync::state::SyncState;
use vault::Registry;

pub struct AppState {
    registry: Mutex<Registry>,
    browser: browser::Browser,
    browser_marker: Option<PathBuf>,
    backup_retention: Mutex<usize>,
    touch_id: Option<touch_id::TouchId>,
    os_session: os_session::SessionLock,
    store_path: Option<PathBuf>,
    sync: Mutex<SyncState>,
    session_access: Mutex<sync::session::SessionAccess>,
    sync_operation: tauri::async_runtime::Mutex<()>,
    install_operation: tauri::async_runtime::Mutex<()>,
    conflict_tokens: Mutex<sync::conflict::ConflictTokens>,
    status_cache: sync::state::StatusCache,
    sync_path: Option<PathBuf>,
    exit_confirmed: AtomicBool,
    /// Токен устройства и ключ шифрования названий: системное хранилище ключей.
    credentials: Arc<dyn CredentialStore>,
}

impl AppState {
    pub fn new(registry: Registry, store_path: Option<PathBuf>) -> Self {
        Self::with_paths(registry, store_path, None)
    }

    /// Состояние с хранилищем учётных данных в памяти — для тестов.
    pub fn with_paths(registry: Registry, store_path: Option<PathBuf>, sync_path: Option<PathBuf>) -> Self {
        Self::with_credentials(registry, store_path, sync_path, Arc::new(MemoryStore::default()))
    }

    pub fn with_credentials(
        registry: Registry,
        store_path: Option<PathBuf>,
        sync_path: Option<PathBuf>,
        credentials: Arc<dyn CredentialStore>,
    ) -> Self {
        let backup_retention = backups::load_retention(store_path.as_deref());
        let sync = sync_path.as_deref().map(SyncState::load).unwrap_or_default();
        Self {
            registry: Mutex::new(registry),
            browser: Default::default(),
            browser_marker: None,
            backup_retention: Mutex::new(backup_retention),
            touch_id: None,
            os_session: Default::default(),
            store_path,
            sync: Mutex::new(sync),
            session_access: Default::default(),
            sync_operation: Default::default(),
            install_operation: Default::default(),
            conflict_tokens: Default::default(),
            status_cache: Default::default(),
            sync_path,
            exit_confirmed: AtomicBool::new(false),
            credentials,
        }
    }

    pub fn registry(&self) -> MutexGuard<'_, Registry> {
        // Паника внутри команды не должна навсегда блокировать доступ к базам.
        self.registry.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub(crate) fn os_session_blocked(&self) -> bool {
        self.os_session.blocked()
    }

    pub fn sync(&self) -> MutexGuard<'_, SyncState> {
        self.sync.lock().unwrap_or_else(|e| e.into_inner())
    }

    // Removing a local vault does not remove its account-specific sync links.
    // A new file must not inherit such a link, even when the owner is signed out.
    pub(crate) fn ensure_unlinked_destination(&self, dest: &std::path::Path) -> error::AppResult<()> {
        let sync = self.sync();
        let reserved = sync.vaults.keys().chain(sync.inactive.values().flat_map(|links| links.keys()));
        for id in reserved {
            if fsutil::same_destination(std::path::Path::new(id), dest) {
                return Err(error::AppError::new(
                    "destination_linked",
                    "Этот путь связан с облачной базой. Выберите другое имя файла.",
                ));
            }
        }
        Ok(())
    }

    pub fn credentials(&self) -> &dyn CredentialStore {
        self.credentials.as_ref()
    }

    pub fn persist(&self, registry: &Registry) {
        if let Some(path) = &self.store_path {
            store::save(path, &registry.paths());
        }
    }

    pub fn persist_sync(&self, sync: &SyncState) -> error::AppResult<()> {
        match &self.sync_path {
            Some(path) => sync.save(path),
            None => Ok(()),
        }
    }

    /// Только команда quit_app вызывается после проверки черновика на фронтенде.
    pub(crate) fn confirm_exit(&self) {
        self.exit_confirmed.store(true, Ordering::Release);
    }

    fn take_confirmed_exit(&self, code: Option<i32>) -> bool {
        // Явное завершение через quit_app отправляет код 0. Неявные события
        // закрытия и запросы с другими кодами не используют это подтверждение.
        code == Some(0) && self.exit_confirmed.swap(false, Ordering::AcqRel)
    }
}

/// Подключает все команды приложения. Вынесено отдельно, чтобы тот же набор
/// команд можно было проверить в интеграционных тестах на тестовом рантайме.
pub fn with_handlers<R: tauri::Runtime>(builder: tauri::Builder<R>) -> tauri::Builder<R> {
    builder.invoke_handler(os_session::guard(tauri::generate_handler![
        browser::browser_status,
        browser::browser_enable,
        browser::browser_retry_pairings,
        browser::browser_revoke,
        browser::browser_revoke_device,
        browser::browser_revoke_grant,
        browser::browser_pending,
        browser::browser_respond,
        backups::get_backup_retention,
        backups::set_backup_retention,
        commands::checkpoint_editor,
        updates::update_info,
        updates::check_update,
        updates::install_update,
        commands::list_vaults,
        commands::add_vault,
        commands::create_vault,
        commands::create_key_file,
        commands::change_vault_credentials,
        vault::bulk::apply_bulk,
        vault::admin::rename_vault,
        vault::admin::reveal_vault,
        backups::list_backups,
        backups::preview_backup,
        backups::restore_backup,
        commands::remove_vault,
        commands::unlock_vault,
        touch_id::touch_id_status,
        touch_id::enable_touch_id,
        touch_id::disable_touch_id,
        touch_id::unlock_vault_touch_id,
        touch_id::cancel_touch_id,
        commands::lock_vault,
        commands::lock_all_vaults,
        commands::idle_lock,
        os_session::os_session_status,
        os_session::os_session_seal,
        commands::vault_snapshot,
        commands::entry_detail,
        commands::create_entry,
        commands::update_entry,
        commands::set_favorite,
        commands::delete_entry,
        commands::move_entry,
        commands::restore_entry,
        commands::create_group,
        commands::rename_group,
        commands::delete_group,
        commands::restore_group,
        commands::save_vault,
        commands::save_vault_as,
        commands::search_entries,
        commands::password_report,
        commands::totp_code,
        commands::totp_from_secret,
        commands::generate_totp_secret,
        commands::add_attachment,
        commands::export_attachment,
        commands::remove_attachment,
        commands::generate_password,
        wallet::wallet_addresses,
        commands::copy_secret,
        commands::copy_entry_field,
        commands::open_url,
        commands::quit_app,
        sync::commands::sync_config,
        sync::commands::sync_set_server,
        sync::commands::sync_server_config,
        sync::commands::sync_register,
        sync::commands::sync_login,
        sync::commands::sync_logout,
        sync::commands::sync_unlock,
        sync::commands::sync_verify_email,
        sync::commands::sync_resend_code,
        sync::commands::sync_account,
        sync::commands::sync_delete_account,
        sync::commands::sync_devices,
        sync::commands::sync_rename_device,
        sync::commands::sync_revoke_device,
        sync::commands::sync_revoke_others,
        sync::commands::sync_link,
        sync::commands::sync_attach,
        sync::commands::sync_download,
        sync::commands::sync_conflict_preview,
        sync::commands::sync_resolve,
        sync::commands::sync_keep_both,
        sync::commands::sync_remote_vaults,
        sync::commands::sync_unlink,
        sync::commands::sync_now,
        sync::commands::sync_check_updates,
        sync::commands::sync_background,
        sync::commands::sync_all,
        sync::commands::sync_revisions,
        sync::commands::sync_restore,
    ]))
}

fn request_close<R: tauri::Runtime>(app: &tauri::AppHandle<R>) {
    // При раннем запросе, когда JavaScript ещё не слушает события, окно
    // остаётся открытым. Повторный запрос после загрузки будет обработан.
    if let Some(window) = app.get_webview_window("main") {
        let _ = window.show();
        let _ = window.unminimize();
        let _ = window.set_focus();
        let _ = window.emit("close-requested", ());
    }
}

#[cfg(target_os = "macos")]
const QUIT_MENU_ID: &str = "passmanager-quit";

#[cfg(target_os = "macos")]
fn guarded_macos_menu<R: tauri::Runtime>(app: &tauri::AppHandle<R>) -> tauri::Result<tauri::menu::Menu<R>> {
    use tauri::menu::{
        AboutMetadata, HELP_SUBMENU_ID, Menu, MenuItem, PredefinedMenuItem as Native, Submenu, WINDOW_SUBMENU_ID,
    };

    // Стандартный пункт Quit на macOS вызывает NSApplication.terminate:
    // напрямую и может обойти все события закрытия Tauri. Сохраняем
    // обычное меню, а выход направляем через собственное событие.
    let package = app.package_info();
    let config = app.config();
    let about = AboutMetadata {
        name: Some(package.name.clone()),
        version: Some(package.version.to_string()),
        copyright: config.bundle.copyright.clone(),
        authors: config.bundle.publisher.clone().map(|author| vec![author]),
        ..Default::default()
    };
    let quit = MenuItem::with_id(app, QUIT_MENU_ID, format!("Quit {}", package.name), true, Some("Cmd+Q"))?;
    let application = Submenu::with_items(
        app,
        &package.name,
        true,
        &[
            &Native::about(app, None, Some(about))?,
            &Native::separator(app)?,
            &Native::services(app, None)?,
            &Native::separator(app)?,
            &Native::hide(app, None)?,
            &Native::hide_others(app, None)?,
            &Native::separator(app)?,
            &quit,
        ],
    )?;
    let file = Submenu::with_items(app, "File", true, &[&Native::close_window(app, None)?])?;
    let edit = Submenu::with_items(
        app,
        "Edit",
        true,
        &[
            &Native::undo(app, None)?,
            &Native::redo(app, None)?,
            &Native::separator(app)?,
            &Native::cut(app, None)?,
            &Native::copy(app, None)?,
            &Native::paste(app, None)?,
            &Native::select_all(app, None)?,
        ],
    )?;
    let view = Submenu::with_items(app, "View", true, &[&Native::fullscreen(app, None)?])?;
    let window = Submenu::with_id_and_items(
        app,
        WINDOW_SUBMENU_ID,
        "Window",
        true,
        &[
            &Native::minimize(app, None)?,
            &Native::maximize(app, None)?,
            &Native::separator(app)?,
            &Native::close_window(app, None)?,
        ],
    )?;
    let help = Submenu::with_id_and_items(app, HELP_SUBMENU_ID, "Help", true, &[])?;
    Menu::with_items(app, &[&application, &file, &edit, &view, &window, &help])
}

// A second process must never clear another writer's recovery record.
// Keep the handle alive throughout the process. The OS releases its lock
// after a crash. Never unlink the file while a competing process may use it.
struct ProfileLock(std::fs::File);

impl ProfileLock {
    fn acquire(dir: &std::path::Path) -> Result<Self, std::fs::TryLockError> {
        std::fs::create_dir_all(dir).map_err(std::fs::TryLockError::Error)?;
        let mut options = std::fs::OpenOptions::new();
        options.create(true).truncate(false).read(true).write(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options
                .mode(0o600)
                .custom_flags(rustix::fs::OFlags::NOFOLLOW.bits() as i32);
        }
        let lock = Self(
            options
                .open(dir.join("profile.lock"))
                .map_err(std::fs::TryLockError::Error)?,
        );
        lock.0.try_lock()?;
        Ok(lock)
    }
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    // A native messaging child only relays one framed request. Never start a second GUI.
    if browser::host_mode() {
        return;
    }
    let builder = tauri::Builder::default()
        .plugin(tauri_plugin_updater::Builder::new().build())
        .plugin(tauri_plugin_opener::init())
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_clipboard_manager::init());
    #[cfg(target_os = "macos")]
    let builder = builder.menu(guarded_macos_menu).on_menu_event(|app, event| {
        if event.id() == QUIT_MENU_ID {
            request_close(app);
        }
    });
    with_handlers(builder.setup(|app| {
        let directory = app.path().app_config_dir()?;
        match ProfileLock::acquire(&directory) {
            Ok(lock) => { app.manage(lock); }
            Err(error) => {
                use tauri_plugin_dialog::DialogExt;
                let message = match error {
                    std::fs::TryLockError::WouldBlock => "Passmanager уже запущен. Перейдите к открытому окну.\nPassmanager is already running. Switch to its open window.",
                    _ => "Нет доступа к папке настроек Passmanager.\nCannot access the Passmanager settings folder.",
                };
                if let Some(window) = app.get_webview_window("main") {
                    let _ = window.hide();
                }
                let handle = app.handle().clone();
                app.dialog().message(message).title("Passmanager").show(move |_| handle.exit(1));
                return Ok(());
            }
        }
        let store_path = directory.join("vaults.json");
        let sync_path = sync::commands::state_path(&directory);
        let mut registry = Registry::with_recovery(directory.join("recovery"));
        for vault_path in store::load(&store_path) {
            let _ = registry.add_saved_path(&vault_path);
        }
        let mut state = AppState::with_credentials(
            registry,
            Some(store_path),
            Some(sync_path),
            Arc::new(KeyringStore::new("dev.passmanager.app.sync")),
        );
        #[cfg(windows)]
        let parent = app.get_webview_window("main").and_then(|window| window.hwnd().ok()).map(|hwnd| hwnd.0 as usize);
        #[cfg(not(windows))]
        let parent = None;
        state.browser_marker = app.path().app_local_data_dir().ok().map(|dir| dir.join(browser::PAIRING_MARKER));
        state.touch_id = touch_id::TouchId::system(app.path().app_local_data_dir().ok(), parent);
        app.manage(state);
        os_session::install(app.handle());
        browser::restore(app.handle());

        // Только фронтенд знает, есть ли правки в ещё не применённой форме.
        // Он проверяет черновик и базы, затем вызывает quit_app.
        if let Some(window) = app.get_webview_window("main") {
            let handle = app.handle().clone();
            window.on_window_event(move |event| {
                if let tauri::WindowEvent::CloseRequested { api, .. } = event {
                    api.prevent_close();
                    request_close(&handle);
                }
            });
        }
        Ok(())
    }))
    .build(tauri::generate_context!())
    .expect("error while building tauri application")
    .run(|app, event| {
        if let tauri::RunEvent::Exit = event {
            if let Some(state) = app.try_state::<AppState>() {
                state.browser.flush_pairings(&state);
            }
        }
        if let tauri::RunEvent::ExitRequested { api, code, .. } = event {
            if app.try_state::<AppState>().is_some_and(|state| !state.take_confirmed_exit(code)) {
                api.prevent_exit();
                request_close(app);
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn missing_linked_paths_are_reserved_across_account_changes() {
        let state = AppState::new(Registry::default(), None);
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("old.kdbx");
        let id = path.to_string_lossy().to_string();
        state.sync().vaults.insert(id.clone(), Default::default());
        assert_eq!(state.ensure_unlinked_destination(&path).unwrap_err().code, "destination_linked");
        let old = std::mem::take(&mut state.sync().vaults);
        state.sync().inactive.insert("other".into(), old);
        assert!(state.ensure_unlinked_destination(&path).is_err());
        assert!(state.ensure_unlinked_destination(&dir.path().join("new.kdbx")).is_ok());
    }

    #[test]
    fn only_one_process_can_manage_drafts_in_a_profile() {
        let directory = tempfile::tempdir().unwrap();
        let other_profile = tempfile::tempdir().unwrap();
        let first = ProfileLock::acquire(directory.path()).unwrap();
        assert!(matches!(
            ProfileLock::acquire(directory.path()),
            Err(std::fs::TryLockError::WouldBlock)
        ));
        assert!(ProfileLock::acquire(other_profile.path()).is_ok());
        drop(first);
        assert!(ProfileLock::acquire(directory.path()).is_ok());
    }

    #[test]
    fn exit_requires_one_shot_confirmation_from_quit_command() {
        let state = AppState::new(Registry::default(), None);
        assert!(!state.take_confirmed_exit(None));
        assert!(!state.take_confirmed_exit(Some(0)));

        state.confirm_exit();
        assert!(!state.take_confirmed_exit(None));
        assert!(!state.take_confirmed_exit(Some(1)));
        assert!(state.take_confirmed_exit(Some(0)));
        assert!(!state.take_confirmed_exit(Some(0)));
    }
}
