pub mod commands;
pub mod dto;
pub mod error;
pub mod fsutil;
pub mod password;
pub mod store;
pub mod sync;
pub mod totp;
pub mod vault;

use std::path::PathBuf;
use std::sync::{Arc, Mutex, MutexGuard};

use tauri::{Emitter, Manager};

use sync::credentials::{CredentialStore, KeyringStore, MemoryStore};
use sync::state::SyncState;
use vault::Registry;

pub struct AppState {
    registry: Mutex<Registry>,
    store_path: Option<PathBuf>,
    sync: Mutex<SyncState>,
    sync_operation: tauri::async_runtime::Mutex<()>,
    status_cache: sync::state::StatusCache,
    sync_path: Option<PathBuf>,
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
            store_path,
            sync: Mutex::new(sync),
            sync_operation: Default::default(),
            status_cache: Default::default(),
            sync_path,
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
        commands::lock_vault,
        commands::lock_all_vaults,
        commands::idle_lock,
        commands::vault_snapshot,
        commands::entry_detail,
        commands::create_entry,
        commands::update_entry,
        commands::delete_entry,
        commands::move_entry,
        commands::restore_entry,
        commands::create_group,
        commands::rename_group,
        commands::delete_group,
        commands::save_vault,
        commands::save_vault_as,
        commands::search_entries,
        commands::totp_code,
        commands::totp_from_secret,
        commands::generate_totp_secret,
        commands::add_attachment,
        commands::export_attachment,
        commands::remove_attachment,
        commands::generate_password,
        commands::copy_secret,
        commands::open_url,
        commands::quit_app,
        sync::commands::sync_config,
        sync::commands::sync_set_server,
        sync::commands::sync_register,
        sync::commands::sync_login,
        sync::commands::sync_logout,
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
        sync::commands::sync_resolve,
        sync::commands::sync_remote_vaults,
        sync::commands::sync_unlink,
        sync::commands::sync_now,
        sync::commands::sync_all,
        sync::commands::sync_revisions,
        sync::commands::sync_restore,
    ])
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    with_handlers(
        tauri::Builder::default()
            .plugin(tauri_plugin_opener::init())
            .plugin(tauri_plugin_dialog::init())
            .plugin(tauri_plugin_clipboard_manager::init())
            .setup(|app| {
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
                app.manage(AppState::with_credentials(
                    registry,
                    store_path,
                    sync_path,
                    Arc::new(KeyringStore::new("dev.passmanager.app.sync")),
                ));

                // Закрытие окна с несохранёнными изменениями откладывается:
                // фронтенд спрашивает подтверждение и сам вызывает quit_app.
                if let Some(window) = app.get_webview_window("main") {
                    let handle = app.handle().clone();
                    window.on_window_event(move |event| {
                        if let tauri::WindowEvent::CloseRequested { api, .. } = event {
                            let state = handle.state::<AppState>();
                            if state.registry().list().iter().any(|vault| vault.dirty) {
                                api.prevent_close();
                                let _ = handle.emit("close-requested", ());
                            }
                        }
                    });
                }
                Ok(())
            }),
    )
    .run(tauri::generate_context!())
    .expect("error while running tauri application")
}
