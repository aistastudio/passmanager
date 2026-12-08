use std::fs;
use std::path::{Path, PathBuf};
use std::time::Duration;

use tauri::{AppHandle, State};
use tauri_plugin_clipboard_manager::ClipboardExt;
use tauri_plugin_opener::OpenerExt;
use zeroize::Zeroize;

use crate::dto::{
    EntryDetail, EntryInput, PasswordOptions, SearchHit, TotpCode, VaultInfo, VaultSnapshot,
};
use crate::error::{AppError, AppResult};
use crate::fsutil::write_atomic;
use crate::password;
use crate::vault;
use crate::AppState;

#[tauri::command(async)]
pub fn list_vaults(state: State<'_, AppState>) -> Vec<VaultInfo> {
    state.registry().list()
}

#[tauri::command(async)]
pub fn add_vault(state: State<'_, AppState>, path: String) -> AppResult<VaultInfo> {
    let mut registry = state.registry();
    let info = registry.add(Path::new(&path))?;
    state.persist(&registry);
    Ok(info)
}

#[tauri::command(async)]
pub fn remove_vault(state: State<'_, AppState>, id: String) -> AppResult<Vec<VaultInfo>> {
    let mut registry = state.registry();
    registry.remove(&id)?;
    state.persist(&registry);
    Ok(registry.list())
}

#[tauri::command(async)]
pub fn unlock_vault(state: State<'_, AppState>, id: String, mut password: String) -> AppResult<VaultSnapshot> {
    // Расшифровка (KDF) выполняется вне блокировки, чтобы не блокировать другие базы.
    let path = state.registry().path_of(&id)?;
    let opened = vault::open_file(&path, &password);
    password.zeroize();
    let opened = opened?;

    let mut registry = state.registry();
    registry.install(&id, opened)?;
    registry.snapshot(&id)
}

#[tauri::command(async)]
pub fn lock_vault(state: State<'_, AppState>, id: String) -> AppResult<VaultInfo> {
    state.registry().lock(&id)
}

#[tauri::command(async)]
pub fn lock_all_vaults(state: State<'_, AppState>) -> Vec<VaultInfo> {
    state.registry().lock_all()
}

#[tauri::command(async)]
pub fn vault_snapshot(state: State<'_, AppState>, id: String) -> AppResult<VaultSnapshot> {
    state.registry().snapshot(&id)
}

#[tauri::command(async)]
pub fn entry_detail(state: State<'_, AppState>, vault_id: String, entry_id: String) -> AppResult<EntryDetail> {
    state.registry().entry_detail(&vault_id, &entry_id)
}

#[tauri::command(async)]
pub fn create_entry(
    state: State<'_, AppState>,
    vault_id: String,
    group_id: String,
    input: EntryInput,
) -> AppResult<EntryDetail> {
    state.registry().create_entry(&vault_id, &group_id, &input)
}

#[tauri::command(async)]
pub fn update_entry(
    state: State<'_, AppState>,
    vault_id: String,
    entry_id: String,
    input: EntryInput,
) -> AppResult<EntryDetail> {
    state.registry().update_entry(&vault_id, &entry_id, &input)
}

#[tauri::command(async)]
pub fn delete_entry(state: State<'_, AppState>, vault_id: String, entry_id: String) -> AppResult<()> {
    state.registry().delete_entry(&vault_id, &entry_id)
}

#[tauri::command(async)]
pub fn move_entry(
    state: State<'_, AppState>,
    vault_id: String,
    entry_id: String,
    group_id: String,
) -> AppResult<EntryDetail> {
    state.registry().move_entry(&vault_id, &entry_id, &group_id)
}

#[tauri::command(async)]
pub fn restore_entry(
    state: State<'_, AppState>,
    vault_id: String,
    entry_id: String,
    index: usize,
) -> AppResult<EntryDetail> {
    state.registry().restore_entry(&vault_id, &entry_id, index)
}

#[tauri::command(async)]
pub fn create_group(
    state: State<'_, AppState>,
    vault_id: String,
    parent_id: String,
    name: String,
) -> AppResult<VaultSnapshot> {
    state.registry().create_group(&vault_id, &parent_id, &name)
}

#[tauri::command(async)]
pub fn rename_group(
    state: State<'_, AppState>,
    vault_id: String,
    group_id: String,
    name: String,
) -> AppResult<VaultSnapshot> {
    state.registry().rename_group(&vault_id, &group_id, &name)
}

#[tauri::command(async)]
pub fn delete_group(state: State<'_, AppState>, vault_id: String, group_id: String) -> AppResult<VaultSnapshot> {
    state.registry().delete_group(&vault_id, &group_id)
}

#[tauri::command(async)]
pub fn save_vault(state: State<'_, AppState>, id: String, allow_upgrade: bool) -> AppResult<VaultInfo> {
    let prepared = state.registry().prepare_save(&id, allow_upgrade)?;

    match write_atomic(&prepared.path, &prepared.data) {
        Ok(()) => state.registry().mark_saved(&id, prepared.revision),
        Err(error) => {
            state.registry().restore_version(&id, prepared.previous_version);
            Err(error)
        }
    }
}

#[tauri::command(async)]
pub fn save_vault_as(state: State<'_, AppState>, id: String, path: String) -> AppResult<VaultInfo> {
    let dest = resolve_dest(Path::new(&path))?;
    let (prepared, info) = state.registry().prepare_save_as(&id, &dest)?;

    if let Err(error) = write_atomic(&prepared.path, &prepared.data) {
        let mut registry = state.registry();
        let _ = registry.remove(&info.id);
        return Err(error);
    }

    let registry = state.registry();
    state.persist(&registry);
    Ok(info)
}

#[tauri::command(async)]
pub fn search_entries(state: State<'_, AppState>, query: String) -> Vec<SearchHit> {
    state.registry().search(&query, 300)
}

#[tauri::command(async)]
pub fn totp_code(state: State<'_, AppState>, vault_id: String, entry_id: String) -> AppResult<TotpCode> {
    state.registry().totp(&vault_id, &entry_id)
}

/// Код TOTP по секрету или ссылке, введённым вручную. Ничего не сохраняет.
#[tauri::command(async)]
pub fn totp_from_secret(secret: String) -> AppResult<TotpCode> {
    vault::totp_code_from_secret(&secret)
}

/// Новый случайный секрет TOTP (Base32) для настройки двухфакторной аутентификации.
#[tauri::command(async)]
pub fn generate_totp_secret() -> AppResult<String> {
    crate::totp::generate_secret()
}

#[tauri::command(async)]
pub fn add_attachment(
    state: State<'_, AppState>,
    vault_id: String,
    entry_id: String,
    path: String,
) -> AppResult<EntryDetail> {
    let mut registry = state.registry();
    registry.add_attachment(&vault_id, &entry_id, Path::new(&path))
}

#[tauri::command(async)]
pub fn export_attachment(
    state: State<'_, AppState>,
    vault_id: String,
    entry_id: String,
    name: String,
    path: String,
) -> AppResult<()> {
    let data = state.registry().attachment_data(&vault_id, &entry_id, &name)?;
    let dest = resolve_dest(Path::new(&path))?;
    fs::write(&dest, data).map_err(|e| AppError::new("io", format!("Не удалось сохранить файл: {e}")))
}

#[tauri::command(async)]
pub fn remove_attachment(
    state: State<'_, AppState>,
    vault_id: String,
    entry_id: String,
    name: String,
) -> AppResult<EntryDetail> {
    state.registry().remove_attachment(&vault_id, &entry_id, &name)
}

#[tauri::command(async)]
pub fn generate_password(options: PasswordOptions) -> AppResult<String> {
    password::generate(&options)
}

/// Копирует секрет в буфер обмена и (опционально) очищает его через указанное
/// время, если пользователь не успел скопировать что-то другое.
#[tauri::command(async)]
pub fn copy_secret<R: tauri::Runtime>(
    app: AppHandle<R>,
    text: String,
    clear_after_secs: Option<u64>,
) -> AppResult<()> {
    app.clipboard()
        .write_text(text.clone())
        .map_err(|e| AppError::internal(format!("Не удалось скопировать: {e}")))?;

    if let Some(secs) = clear_after_secs.filter(|s| *s > 0) {
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_secs(secs));
            let clipboard = app.clipboard();
            if clipboard.read_text().ok().as_deref() == Some(text.as_str()) {
                let _ = clipboard.write_text(String::new());
            }
        });
    }
    Ok(())
}

#[tauri::command(async)]
pub fn open_url<R: tauri::Runtime>(app: AppHandle<R>, url: String) -> AppResult<()> {
    let trimmed = url.trim();
    let lower = trimmed.to_ascii_lowercase();
    if !(lower.starts_with("https://") || lower.starts_with("http://")) || trimmed.chars().any(char::is_control) {
        return Err(AppError::invalid("Можно открывать только ссылки http:// и https://"));
    }

    app.opener()
        .open_url(trimmed, None::<&str>)
        .map_err(|e| AppError::internal(format!("Не удалось открыть ссылку: {e}")))
}

/// Создаёт новую пустую базу KDBX 4.1 и открывает её.
#[tauri::command(async)]
pub fn create_vault(
    state: State<'_, AppState>,
    path: String,
    mut password: String,
    name: String,
) -> AppResult<VaultSnapshot> {
    let dest = resolve_dest(Path::new(&path))?;
    if dest.exists() {
        password.zeroize();
        return Err(AppError::invalid("Файл с таким именем уже существует"));
    }

    // KDF выполняется вне блокировки, чтобы не блокировать другие базы.
    let created = vault::create_database(name.trim(), &password);
    password.zeroize();
    let (open, data) = created?;

    write_atomic(&dest, &data)?;

    let mut registry = state.registry();
    let info = registry.install_new(dest, open)?;
    state.persist(&registry);
    registry.snapshot(&info.id)
}

/// Завершает приложение (после подтверждения о несохранённых изменениях).
#[tauri::command(async)]
pub fn quit_app<R: tauri::Runtime>(app: AppHandle<R>) {
    app.exit(0);
}

/// Приводит путь назначения к абсолютному: файл может ещё не существовать,
/// поэтому канонизируется только родительская папка.
fn resolve_dest(path: &Path) -> AppResult<PathBuf> {
    let name = path
        .file_name()
        .ok_or_else(|| AppError::invalid("Некорректный путь"))?;
    let parent = match path.parent() {
        Some(parent) if !parent.as_os_str().is_empty() => parent,
        _ => Path::new("."),
    };
    let parent = fs::canonicalize(parent)
        .map_err(|_| AppError::new("io", format!("Папка недоступна: {}", parent.display())))?;
    Ok(parent.join(name))
}

