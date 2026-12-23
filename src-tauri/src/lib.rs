pub mod commands;
pub mod dto;
pub mod error;
pub mod fsutil;
pub mod password;
pub mod store;
pub mod sync;
pub mod totp;
mod touch_id;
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
    touch_id: Option<touch_id::TouchId>,
    store_path: Option<PathBuf>,
    sync: Mutex<SyncState>,
    session_access: Mutex<sync::session::SessionAccess>,
    sync_operation: tauri::async_runtime::Mutex<()>,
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
        let sync = sync_path.as_deref().map(SyncState::load).unwrap_or_default();
        Self {
            registry: Mutex::new(registry),
            touch_id: None,
            store_path,
            sync: Mutex::new(sync),
            session_access: Default::default(),
            sync_operation: Default::default(),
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

    pub fn sync(&self) -> MutexGuard<'_, SyncState> {
        self.sync.lock().unwrap_or_else(|e| e.into_inner())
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
    builder.invoke_handler(tauri::generate_handler![
        commands::list_vaults,
        commands::add_vault,
        commands::create_vault,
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
    ])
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

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    let builder = tauri::Builder::default()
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
        let config_dir = app.path().app_config_dir().ok();
        let store_path = config_dir.as_ref().map(|dir| dir.join("vaults.json"));
        let sync_path = config_dir.as_deref().map(sync::commands::state_path);

        let mut registry = Registry::default();
        if let Some(path) = &store_path {
            for vault_path in store::load(path) {
                // Недоступные файлы просто не попадают в список.
                let _ = registry.add(&vault_path);
            }
        }
        let mut state = AppState::with_credentials(
            registry,
            store_path,
            sync_path,
            Arc::new(KeyringStore::new("dev.passmanager.app.sync")),
        );
        state.touch_id = touch_id::TouchId::system(app.path().app_local_data_dir().ok());
        app.manage(state);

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
        if let tauri::RunEvent::ExitRequested { api, code, .. } = event {
            if !app.state::<AppState>().take_confirmed_exit(code) {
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
