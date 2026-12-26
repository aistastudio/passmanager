use std::fs;
use std::path::{Path, PathBuf};
use std::time::Duration;

use tauri::{AppHandle, State};
use tauri_plugin_clipboard_manager::ClipboardExt;
use tauri_plugin_opener::OpenerExt;
use zeroize::{Zeroize, Zeroizing};

use crate::AppState;
use crate::dto::{
    CopyField, EntryDetail, EntryInput, PasswordIssue, PasswordOptions, SearchAccess, SearchFilters, SearchHit,
    TotpCode, VaultInfo, VaultSnapshot,
};
use crate::error::{AppError, AppResult};
use crate::password;
use crate::vault;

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
    registry.generation(&id)?;
    state.forget_biometric(&id)?;
    registry.remove(&id)?;
    state.persist(&registry);
    Ok(registry.list())
}

#[tauri::command(async)]
pub fn unlock_vault(state: State<'_, AppState>, id: String, password: String) -> AppResult<VaultSnapshot> {
    // Расшифровка (KDF) выполняется вне блокировки, чтобы не блокировать другие базы.
    let password = zeroize::Zeroizing::new(password);
    let (generation, path, draft) = state.registry().begin_unlock(&id)?;
    let opened = match draft {
        Some(draft) => draft.decrypt(&password)?,
        None => (vault::open_file(&path, &password)?, None, false),
    };
    state.registry().finish_unlock(&id, generation, opened)
}

#[tauri::command(async)]
pub fn lock_vault(state: State<'_, AppState>, id: String, discard_changes: Option<bool>) -> AppResult<VaultInfo> {
    let mut registry = state.registry();
    if discard_changes != Some(true) && registry.source_hash(&id)?.is_some() && registry.is_dirty(&id) {
        return Err(AppError::new("dirty", "Сначала сохраните изменения базы"));
    }

    state.cancel_biometric(Some(&id));
    if discard_changes == Some(true) {
        registry.discard_recovery(&id)
    } else {
        registry.lock(&id)
    }
}

#[tauri::command(async)]
pub fn idle_lock(
    state: State<'_, AppState>,
    editor_id: Option<String>,
    editor: Option<String>,
) -> AppResult<Vec<VaultInfo>> {
    state.cancel_biometric(None);
    let editor = editor.map(zeroize::Zeroizing::new);
    state
        .registry()
        .idle_lock(editor_id.as_deref(), editor.as_ref().map(|text| text.as_str()))
}

#[tauri::command(async)]
pub fn lock_all_vaults(state: State<'_, AppState>, discard_changes: Option<bool>) -> AppResult<Vec<VaultInfo>> {
    let mut registry = state.registry();
    if discard_changes != Some(true) && registry.has_open_changes() {
        return Err(AppError::new("dirty", "Сначала сохраните изменения открытых баз"));
    }
    state.cancel_biometric(None);
    if discard_changes == Some(true) {
        registry.discard_open_recovery()
    } else {
        Ok(registry.lock_all())
    }
}

#[tauri::command(async)]
pub fn checkpoint_editor(
    state: State<'_, AppState>,
    id: String,
    session: uuid::Uuid,
    sequence: u64,
    editor: Option<String>,
) -> AppResult<()> {
    state
        .registry()
        .checkpoint_editor(&id, session, sequence, editor.map(Zeroizing::new))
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
    editor_checkpoint: Option<vault::EditorCheckpoint>,
) -> AppResult<EntryDetail> {
    state.registry().mutate(&vault_id, editor_checkpoint, |registry| {
        registry.create_entry(&vault_id, &group_id, &input)
    })
}

#[tauri::command(async)]
pub fn update_entry(
    state: State<'_, AppState>,
    vault_id: String,
    entry_id: String,
    group_id: Option<String>,
    input: EntryInput,
    editor_checkpoint: Option<vault::EditorCheckpoint>,
) -> AppResult<EntryDetail> {
    state.registry().mutate(&vault_id, editor_checkpoint, |registry| {
        registry.update_and_move(&vault_id, &entry_id, &input, group_id.as_deref())
    })
}

#[tauri::command(async)]
pub fn set_favorite(state: State<'_, AppState>, vault_id: String, entry_id: String, favorite: bool) -> AppResult<()> {
    state.registry().mutate(&vault_id, None, |registry| {
        registry.set_favorite(&vault_id, &entry_id, favorite)
    })
}

#[tauri::command(async)]
pub fn delete_entry(state: State<'_, AppState>, vault_id: String, entry_id: String) -> AppResult<()> {
    state
        .registry()
        .mutate(&vault_id, None, |registry| registry.delete_entry(&vault_id, &entry_id))
}

#[tauri::command(async)]
pub fn move_entry(
    state: State<'_, AppState>,
    vault_id: String,
    entry_id: String,
    group_id: String,
) -> AppResult<EntryDetail> {
    state.registry().mutate(&vault_id, None, |registry| {
        registry.move_entry(&vault_id, &entry_id, &group_id)
    })
}

#[tauri::command(async)]
pub fn restore_entry(
    state: State<'_, AppState>,
    vault_id: String,
    entry_id: String,
    index: usize,
) -> AppResult<EntryDetail> {
    state.registry().mutate(&vault_id, None, |registry| {
        registry.restore_entry(&vault_id, &entry_id, index)
    })
}

#[tauri::command(async)]
pub fn create_group(
    state: State<'_, AppState>,
    vault_id: String,
    parent_id: String,
    name: String,
) -> AppResult<VaultSnapshot> {
    state.registry().mutate(&vault_id, None, |registry| {
        registry.create_group(&vault_id, &parent_id, &name)
    })
}

#[tauri::command(async)]
pub fn rename_group(
    state: State<'_, AppState>,
    vault_id: String,
    group_id: String,
    name: String,
) -> AppResult<VaultSnapshot> {
    state.registry().mutate(&vault_id, None, |registry| {
        registry.rename_group(&vault_id, &group_id, &name)
    })
}

#[tauri::command(async)]
pub fn restore_group(
    state: State<'_, AppState>,
    vault_id: String,
    group_id: String,
    parent_id: String,
) -> AppResult<VaultSnapshot> {
    state.registry().mutate(&vault_id, None, |registry| {
        registry.restore_group(&vault_id, &group_id, &parent_id)
    })
}

#[tauri::command(async)]
pub fn delete_group(state: State<'_, AppState>, vault_id: String, group_id: String) -> AppResult<VaultSnapshot> {
    state
        .registry()
        .mutate(&vault_id, None, |registry| registry.delete_group(&vault_id, &group_id))
}

#[tauri::command(async)]
pub fn save_vault(state: State<'_, AppState>, id: String, allow_upgrade: bool) -> AppResult<VaultInfo> {
    let mut registry = state.registry();
    let prepared = registry.prepare_save(&id, allow_upgrade)?;
    let saved_hash = crate::sync::sha256_hex(&prepared.data);
    let write = (|| {
        registry.checkpoint_before_save(&id, &saved_hash)?;
        let hash = registry.source_hash(&id)?.ok_or_else(AppError::locked)?;
        crate::fsutil::replace_vault_checked(&prepared.path, &prepared.data, hash, state.backup_retention())
    })();
    match write {
        Ok(_) => registry.mark_saved_hash(&id, prepared.revision, saved_hash),
        Err(error) => {
            registry.restore_version(&id, prepared.previous_version);
            Err(error)
        }
    }
}

#[tauri::command(async)]
pub fn save_vault_as(state: State<'_, AppState>, id: String, path: String) -> AppResult<VaultInfo> {
    let dest = resolve_dest(Path::new(&path))?;
    let mut registry = state.registry();
    let (prepared, info) = registry.prepare_save_as(&id, &dest)?;

    if let Err(error) = crate::fsutil::write_new(&prepared.path, &prepared.data) {
        let _ = registry.remove(&info.id);
        return Err(error);
    }

    state.persist(&registry);
    Ok(info)
}

#[tauri::command(async)]
pub fn search_entries(state: State<'_, AppState>, query: String, filters: Option<SearchFilters>) -> Vec<SearchHit> {
    state
        .registry()
        .search_with_filters(&query, &filters.unwrap_or_default(), 300)
}

#[tauri::command(async)]
pub fn password_report(state: State<'_, AppState>) -> Vec<PasswordIssue> {
    state.registry().password_report()
}

#[tauri::command(async)]
pub fn totp_code(
    state: State<'_, AppState>,
    vault_id: String,
    entry_id: String,
    access_id: Option<String>,
) -> AppResult<TotpCode> {
    state
        .registry()
        .totp_for_access(&vault_id, &entry_id, access_id.as_deref())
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
    state.registry().mutate(&vault_id, None, |registry| {
        registry.add_attachment(&vault_id, &entry_id, Path::new(&path))
    })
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
    state.registry().mutate(&vault_id, None, |registry| {
        registry.remove_attachment(&vault_id, &entry_id, &name)
    })
}

#[tauri::command(async)]
pub fn generate_password(options: PasswordOptions) -> AppResult<String> {
    password::generate(&options)
}

/// Копирует секрет в буфер обмена и (опционально) очищает его через указанное
/// время, если пользователь не успел скопировать что-то другое.
#[tauri::command(async)]
pub fn copy_secret<R: tauri::Runtime>(app: AppHandle<R>, text: String, clear_after_secs: Option<u64>) -> AppResult<()> {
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
pub fn copy_entry_field<R: tauri::Runtime>(
    app: AppHandle<R>,
    state: State<'_, AppState>,
    vault_id: String,
    entry_id: String,
    access_id: Option<String>,
    field: CopyField,
    clear_after_secs: u64,
    expected: Option<SearchAccess>,
) -> AppResult<()> {
    // Удерживаем блокировку до записи в буфер, чтобы блокировка базы или изменение
    // нумерации доступов не могли произойти между проверкой и копированием.
    let registry = state.registry();
    let text = registry.entry_field_for_copy(&vault_id, &entry_id, access_id.as_deref(), field, expected.as_ref())?;
    copy_secret(app, text, Some(clear_after_secs)).map_err(|_| AppError::internal("Не удалось скопировать поле"))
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

    crate::fsutil::write_new(&dest, &data)?;

    let mut registry = state.registry();
    let info = registry.install_new(dest, open)?;
    state.persist(&registry);
    registry.snapshot(&info.id)
}

/// Завершает приложение (после подтверждения о несохранённых изменениях).
#[tauri::command(async)]
pub fn quit_app<R: tauri::Runtime>(
    app: AppHandle<R>,
    state: State<'_, AppState>,
    discard_changes: Option<bool>,
) -> AppResult<()> {
    state.cancel_biometric(None);
    {
        let mut registry = state.registry();
        registry.check_volatile_drafts()?;
        if discard_changes == Some(true) {
            registry.discard_open_recovery()?;
        } else {
            registry.prepare_clean_exit()?;
        }
    }
    state.confirm_exit();
    app.exit(0);
    Ok(())
}

/// Приводит путь назначения к абсолютному: файл может ещё не существовать,
/// поэтому канонизируется только родительская папка.
pub(crate) fn resolve_dest(path: &Path) -> AppResult<PathBuf> {
    let name = path.file_name().ok_or_else(|| AppError::invalid("Некорректный путь"))?;
    let parent = match path.parent() {
        Some(parent) if !parent.as_os_str().is_empty() => parent,
        _ => Path::new("."),
    };
    let parent =
        fs::canonicalize(parent).map_err(|_| AppError::new("io", format!("Папка недоступна: {}", parent.display())))?;
    Ok(parent.join(name))
}
