//! Команды Tauri для облачной синхронизации: аккаунт, устройства, базы.

use std::fs;
use std::path::{Path, PathBuf};

use passmanager_sync_protocol::meta;
use serde::Serialize;
use tauri::State;
use zeroize::Zeroize;

use crate::AppState;
use crate::error::{AppError, AppResult};
use crate::sync::client::{AccountInfo, RemoteRevision, SyncClient, platform};
use crate::sync::conflict::{self, ConflictPreview, ConflictSnapshot};
use crate::sync::credentials::Interaction;
use crate::sync::engine::{self, MergeReport, SyncAction};
use crate::sync::session::Session;
use crate::sync::sha256_hex;
use crate::sync::state::{Account, VaultSync};

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SyncConfigInfo {
    pub server_url: Option<String>,
    pub account: Option<AccountDto>,
    pub device_id: String,
    pub vaults: Vec<VaultSyncStatus>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AccountDto {
    pub user_id: String,
    pub email: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AuthStatus {
    /// `authenticated` или `verification_required`.
    pub status: String,
    pub email: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct VaultSyncStatus {
    /// Идентификатор базы в приложении.
    pub vault_id: String,
    pub remote_id: Option<String>,
    pub name: Option<String>,
    pub revision: Option<i64>,
    /// Локальный файл отличается от последней синхронизированной ревизии.
    pub local_changed: bool,
    pub last_action: Option<String>,
    pub last_error: Option<String>,
    pub last_warning: Option<String>,
    pub merge: Option<MergeReport>,
    pub conflict_copy: Option<String>,
    pub remote_revision: Option<i64>,
    pub last_checked_at: Option<chrono::DateTime<chrono::Utc>>,
    pub last_check_error: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DeviceDto {
    pub id: String,
    /// Название, расшифрованное на устройстве.
    pub name: String,
    pub platform: String,
    pub created_at: chrono::DateTime<chrono::Utc>,
    pub last_seen_at: chrono::DateTime<chrono::Utc>,
    pub revoked: bool,
    pub current: bool,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RemoteVaultDto {
    pub id: String,
    /// Название, расшифрованное на устройстве.
    pub name: String,
    pub revision: i64,
    pub size: i64,
}

// --- Вспомогательное ---

fn server_url(state: &AppState) -> AppResult<String> {
    state
        .sync()
        .server_url
        .clone()
        .filter(|url| !url.is_empty())
        .ok_or_else(|| AppError::new("sync_not_configured", "Сервер синхронизации не настроен"))
}

fn reset_session(state: &AppState) {
    state.session_access.lock().unwrap_or_else(|e| e.into_inner()).reset();
}

fn session_of(state: &AppState, interaction: Interaction) -> AppResult<Session> {
    let (url, account) = {
        let sync = state.sync();
        let url = sync
            .server_url
            .clone()
            .filter(|url| !url.is_empty())
            .ok_or_else(|| AppError::new("sync_not_configured", "Сервер синхронизации не настроен"))?;
        let account = sync
            .account
            .clone()
            .ok_or_else(|| AppError::new("sync_not_logged_in", "Нет входа в аккаунт"))?;
        (url, account)
    };
    state.session_access.lock().unwrap_or_else(|e| e.into_inner()).read(
        state.credentials(),
        &url,
        &account.user_id,
        &account.device_id,
        interaction,
    )
}

/// Единственная команда восстановления сеанса, которой разрешён диалог Keychain.
#[tauri::command]
pub async fn sync_unlock(state: State<'_, AppState>, server_url: String, user_id: String) -> AppResult<()> {
    let _operation = state.sync_operation.lock().await;
    if !matches_account(&state.sync(), &server_url, &user_id) {
        return Err(AppError::new("sync_not_logged_in", "Аккаунт изменился"));
    }
    session_of(&state, Interaction::UserInitiated).map(|_| ())
}

fn client_of(state: &AppState) -> AppResult<(SyncClient, Session)> {
    let session = session_of(state, Interaction::Silent)?;
    let client = SyncClient::new(&session.server_url, Some(session.device_token.clone()))?;
    Ok((client, session))
}

// The caller holds sync_operation until the local rekey has committed.
pub(crate) async fn check_credential_change(state: &AppState, id: &str, source_hash: &str) -> AppResult<()> {
    let pending = || {
        AppError::new(
            "credentials_sync_pending",
            "Сначала синхронизируйте базу и разрешите конфликты версий.",
        )
    };
    let link = {
        let sync = state.sync();
        if sync.inactive.values().any(|links| links.contains_key(id)) {
            return Err(pending());
        }
        sync.vaults.get(id).cloned()
    };
    let Some(link) = link else {
        return Ok(());
    };
    if link.conflict_copy.is_some() || link.synced_sha256 != source_hash {
        return Err(pending());
    }
    let remote = client_of(state)?.0.get_vault(&link.vault_id).await?;
    if remote.id != link.vault_id || remote.revision != link.base_revision || remote.sha256 != link.synced_sha256 {
        return Err(pending());
    }
    Ok(())
}

fn encrypt_name(session: &Session, kind: &str, name: &str) -> String {
    meta::encrypt_name(&session.metadata_key(), kind.as_bytes(), name)
}

fn decrypt_name(session: &Session, kind: &str, encoded: &str) -> String {
    meta::decrypt_name(&session.metadata_key(), kind.as_bytes(), encoded).unwrap_or_else(|_| "Без названия".to_string())
}

fn device_title() -> String {
    format!(
        "Passmanager на {}",
        match platform() {
            "macos" => "macOS",
            "windows" => "Windows",
            "linux" => "Linux",
            other => other,
        }
    )
}

fn status_from(vault_id: &str, link: &VaultSync) -> VaultSyncStatus {
    VaultSyncStatus {
        vault_id: vault_id.to_string(),
        remote_id: Some(link.vault_id.clone()),
        name: Some(link.name.clone()),
        revision: Some(link.base_revision),
        local_changed: link.conflict_copy.is_some() || link.last_action.as_deref() == Some("skipped"),
        last_action: link.last_action.clone(),
        last_error: link.last_error.clone(),
        last_warning: link.last_warning.clone(),
        merge: link.merge.clone(),
        conflict_copy: link.conflict_copy.clone(),
        remote_revision: link.remote_revision,
        last_checked_at: link.last_checked_at,
        last_check_error: link.last_check_error.clone(),
    }
}

fn normalize_url(url: &str) -> AppResult<String> {
    let trimmed = url.trim().trim_end_matches('/');
    let lower = trimmed.to_ascii_lowercase();
    if !(lower.starts_with("https://") || lower.starts_with("http://"))
        || trimmed.chars().any(|c| c.is_control() || c.is_whitespace())
    {
        return Err(AppError::invalid(
            "Адрес сервера должен начинаться с http:// или https://",
        ));
    }
    Ok(trimmed.to_string())
}

// --- Настройка и аккаунт ---

#[tauri::command(async)]
pub fn sync_config(state: State<'_, AppState>) -> SyncConfigInfo {
    let sync = state.sync().clone();
    SyncConfigInfo {
        server_url: sync.server_url.clone(),
        account: sync.account.as_ref().map(|account| AccountDto {
            user_id: account.user_id.clone(),
            email: account.email.clone(),
        }),
        device_id: sync.device_id.clone(),
        vaults: sync
            .vaults
            .iter()
            .map(|(id, link)| {
                let mut status = status_from(id, link);
                match state.status_cache.hash(Path::new(id)) {
                    Ok(hash) => status.local_changed |= hash != link.synced_sha256,
                    Err(_) => status.last_error = Some("Локальный файл недоступен".into()),
                }
                status
            })
            .collect(),
    }
}

/// Сохраняет адрес сервера, проверив, что он отвечает. При смене сервера
/// привязки баз и аккаунт сбрасываются: они относятся к прежнему серверу.
#[tauri::command]
pub async fn sync_set_server(state: State<'_, AppState>, url: String) -> AppResult<SyncConfigInfo> {
    let _operation = state.sync_operation.lock().await;
    let url = normalize_url(&url)?;
    SyncClient::new(&url, None)?.server_config().await?;

    {
        let mut sync = state.sync();
        if sync.server_url.as_deref() != Some(url.as_str()) {
            state.conflict_tokens.lock().unwrap_or_else(|e| e.into_inner()).clear();
            reset_session(&state);
            sync.sign_out();
            sync.server_url = Some(url);
        }
        state.persist_sync(&sync)?;
    }
    Ok(sync_config(state.clone()))
}

#[tauri::command]
pub async fn sync_server_config(state: State<'_, AppState>) -> AppResult<crate::sync::client::ServerConfig> {
    SyncClient::new(&server_url(&state)?, None)?.server_config().await
}

/// Регистрация или вход: OPAQUE выполняется на клиенте, пароль серверу не передаётся.
async fn authenticate(state: &AppState, email: String, mut password: String, register: bool) -> AppResult<AuthStatus> {
    let url = server_url(state)?;
    let client = SyncClient::new(&url, None)?;
    let outcome = if register {
        client.register(&email, password.as_bytes()).await
    } else {
        client.login(&email, password.as_bytes()).await
    };
    password.zeroize();
    let outcome = outcome?;

    let email = email.trim().to_lowercase();
    if outcome.tokens.status != "authenticated" {
        return Ok(AuthStatus {
            status: outcome.tokens.status,
            email,
        });
    }

    let missing = |what: &str| AppError::new("sync_protocol", format!("Сервер не вернул {what}"));
    let device_token = outcome
        .tokens
        .device_token
        .clone()
        .ok_or_else(|| missing("токен устройства"))?;
    let user_id = outcome
        .tokens
        .user_id
        .clone()
        .ok_or_else(|| missing("идентификатор пользователя"))?;
    let device_id = outcome
        .tokens
        .device_id
        .clone()
        .ok_or_else(|| missing("идентификатор устройства"))?;

    // Публичный ключ сервера должен совпадать с тем, что был при первом входе.
    Session::check_server_key(state.credentials(), &url, &outcome.server_public_key)?;

    let session = Session {
        server_url: url.clone(),
        device_token,
        export_key: outcome.export_key,
        server_public_key: Some(outcome.server_public_key),
    };
    reset_session(state);
    session.save(state.credentials())?;

    // Название устройства шифруется ключом метаданных, который появляется только после входа.
    let authed = SyncClient::new(&url, Some(session.device_token.clone()))?;
    let _ = authed
        .rename_device(&device_id, &encrypt_name(&session, "device", &device_title()))
        .await;

    {
        let mut sync = state.sync();
        state.conflict_tokens.lock().unwrap_or_else(|e| e.into_inner()).clear();
        sync.sign_in(Account {
            user_id,
            email: email.clone(),
            device_id,
        });
        state.persist_sync(&sync)?;
    }

    Ok(AuthStatus {
        status: "authenticated".to_string(),
        email,
    })
}

#[tauri::command]
pub async fn sync_register(state: State<'_, AppState>, email: String, mut password: String) -> AppResult<AuthStatus> {
    if password.encode_utf16().count() < 12 {
        password.zeroize();
        return Err(AppError::invalid(
            "Пароль аккаунта должен содержать не менее 12 символов",
        ));
    }
    let _operation = state.sync_operation.lock().await;
    authenticate(&state, email, password, true).await
}

#[tauri::command]
pub async fn sync_login(state: State<'_, AppState>, email: String, password: String) -> AppResult<AuthStatus> {
    let _operation = state.sync_operation.lock().await;
    authenticate(&state, email, password, false).await
}

/// Выход на этом устройстве: устройство отзывается, учётные данные удаляются.
#[tauri::command]
pub async fn sync_logout(state: State<'_, AppState>) -> AppResult<()> {
    let _operation = state.sync_operation.lock().await;
    let url = server_url(&state)?;
    let device_id = state.sync().account.as_ref().map(|account| account.device_id.clone());

    if let (Some(device_id), Ok(session)) = (device_id, session_of(&state, Interaction::UserInitiated)) {
        let client = SyncClient::new(&url, Some(session.device_token.clone()))?;
        // Если сервер недоступен, локальный выход всё равно выполняется.
        let _ = client.revoke_device(&device_id).await;
    }
    reset_session(&state);
    Session::clear(state.credentials(), &url);

    let mut sync = state.sync();
    state.conflict_tokens.lock().unwrap_or_else(|e| e.into_inner()).clear();
    sync.sign_out();
    state.persist_sync(&sync)?;
    Ok(())
}

#[tauri::command]
pub async fn sync_verify_email(state: State<'_, AppState>, email: String, code: String) -> AppResult<()> {
    let url = server_url(&state)?;
    SyncClient::new(&url, None)?.verify_email(&email, code.trim()).await
}

#[tauri::command]
pub async fn sync_resend_code(state: State<'_, AppState>, email: String) -> AppResult<()> {
    let url = server_url(&state)?;
    SyncClient::new(&url, None)?.resend_code(&email).await
}

#[tauri::command]
pub async fn sync_account(state: State<'_, AppState>) -> AppResult<AccountInfo> {
    client_of(&state)?.0.account().await
}

/// Удаление аккаунта вместе со всеми данными на сервере.
#[tauri::command]
pub async fn sync_delete_account(state: State<'_, AppState>) -> AppResult<()> {
    let _operation = state.sync_operation.lock().await;
    let (client, session) = client_of(&state)?;
    client.delete_account().await?;
    reset_session(&state);
    Session::clear(state.credentials(), &session.server_url);

    let mut sync = state.sync();
    state.conflict_tokens.lock().unwrap_or_else(|e| e.into_inner()).clear();
    sync.account = None;
    sync.vaults.clear();
    state.persist_sync(&sync)?;
    Ok(())
}

// --- Устройства ---

#[tauri::command]
pub async fn sync_devices(state: State<'_, AppState>) -> AppResult<Vec<DeviceDto>> {
    let (client, session) = client_of(&state)?;
    let devices = client.devices().await?;
    Ok(devices
        .into_iter()
        .map(|device| DeviceDto {
            name: decrypt_name(&session, "device", &device.name),
            id: device.id,
            platform: device.platform,
            created_at: device.created_at,
            last_seen_at: device.last_seen_at,
            revoked: device.revoked,
            current: device.current,
        })
        .collect())
}

#[tauri::command]
pub async fn sync_rename_device(state: State<'_, AppState>, device_id: String, name: String) -> AppResult<()> {
    let name = name.trim();
    if name.is_empty() || name.chars().count() > 100 {
        return Err(AppError::invalid(
            "Название устройства должно быть от 1 до 100 символов",
        ));
    }
    let (client, session) = client_of(&state)?;
    client
        .rename_device(&device_id, &encrypt_name(&session, "device", name))
        .await
}

#[tauri::command]
pub async fn sync_revoke_device(state: State<'_, AppState>, device_id: String) -> AppResult<()> {
    client_of(&state)?.0.revoke_device(&device_id).await
}

#[tauri::command]
pub async fn sync_revoke_others(state: State<'_, AppState>) -> AppResult<()> {
    client_of(&state)?.0.revoke_other_devices().await
}

// --- Базы ---

fn clean_generation(registry: &crate::vault::Registry, id: &str) -> AppResult<uuid::Uuid> {
    if registry.is_dirty(id) {
        return Err(AppError::new("dirty", "Сначала сохраните изменения базы"));
    }
    registry.generation(id)
}

fn apply_download(
    state: &AppState,
    id: &str,
    generation: uuid::Uuid,
    outcome: &mut engine::SyncOutcome,
) -> AppResult<()> {
    apply_download_locked(&mut state.registry(), id, generation, outcome, state.backup_retention())
}

fn apply_download_locked(
    registry: &mut crate::vault::Registry,
    id: &str,
    generation: uuid::Uuid,
    outcome: &mut engine::SyncOutcome,
    backup_retention: usize,
) -> AppResult<()> {
    registry.check_generation(id, generation)?;
    if let Some((expected, _)) = &outcome.replacement {
        clean_generation(registry, id)?;
        if registry.source_hash(id)?.is_some_and(|hash| hash != expected) {
            return Err(AppError::new(
                "external_change",
                "Файл изменился. Откройте базу заново.",
            ));
        }
        outcome.commit_with_retention(&registry.path_of(id)?, backup_retention)?;
        if let Some(open) = outcome.reopened.take() {
            registry.install(id, open)?;
        } else {
            registry.lock(id)?;
        }
    }
    Ok(())
}

#[tauri::command]
pub async fn sync_download(state: State<'_, AppState>, remote_id: String, path: String) -> AppResult<VaultSyncStatus> {
    let _operation = state.sync_operation.lock().await;
    let dest = crate::commands::resolve_dest(Path::new(&path))?;
    state.ensure_unlinked_destination(&dest)?;
    let (client, session) = client_of(&state)?;
    let remote = client.get_vault(&remote_id).await?;
    if remote.id != remote_id {
        return Err(AppError::new("sync_integrity", "Сервер вернул другую базу"));
    }
    let (revision, bytes) = client.download(&remote_id, Some(remote.revision)).await?;
    if sha256_hex(&bytes) != remote.sha256 || revision != remote.revision {
        return Err(AppError::new("sync_integrity", "Версия файла не совпала с метаданными"));
    }
    engine::check_kdbx(&bytes)?;
    let mut registry = state.registry();
    if registry.has_registered_path(&dest) {
        return Err(AppError::invalid("Этот путь уже используется"));
    }
    crate::fsutil::write_new(&dest, &bytes)?;
    let info = registry.add(&dest)?;
    state.persist(&registry);
    drop(registry);
    let link = VaultSync {
        vault_id: remote_id,
        name: decrypt_name(&session, "vault", &remote.name),
        base_revision: revision,
        synced_sha256: remote.sha256,
        last_action: Some("pulled".into()),
        ..Default::default()
    };
    let status = status_from(&info.id, &link);
    let mut sync = state.sync();
    sync.vaults.insert(info.id, link);
    state.persist_sync(&sync)?;
    Ok(status)
}

fn conflict_link(state: &AppState, vault_id: &str) -> AppResult<VaultSync> {
    state
        .sync()
        .vaults
        .get(vault_id)
        .cloned()
        .filter(|link| link.conflict_copy.is_some())
        .ok_or_else(conflict::stale)
}

fn copy_path(link: &VaultSync) -> AppResult<PathBuf> {
    link.conflict_copy
        .as_ref()
        .map(PathBuf::from)
        .ok_or_else(conflict::stale)
}

fn verify_distinct_files(path: &Path, copy: &Path) -> AppResult<()> {
    if path == copy {
        return Err(AppError::invalid("Конфликтная копия должна быть отдельным файлом"));
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        let local = path.metadata()?;
        let remote = copy.metadata()?;
        if local.dev() == remote.dev() && local.ino() == remote.ino() {
            return Err(AppError::invalid("Конфликтная копия должна быть отдельным файлом"));
        }
    }
    Ok(())
}

// Для переноса облачной привязки удерживаем оба файловых замка до записи
// состояния. Это также согласуется с проверкой при сохранении базы.
fn lock_conflict_file(path: &Path, expected: &str) -> AppResult<fs::File> {
    use std::io::Read;
    let mut file = fs::File::open(path)?;
    file.try_lock()
        .map_err(|_| AppError::new("busy", "Файл занят другим приложением"))?;
    let mut bytes = Vec::new();
    file.read_to_end(&mut bytes)?;
    if sha256_hex(&bytes) != expected {
        return Err(conflict::stale());
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        let opened = file.metadata()?;
        let current = path.metadata()?;
        if opened.dev() != current.dev() || opened.ino() != current.ino() {
            return Err(conflict::stale());
        }
    }
    Ok(file)
}

fn validate_snapshot(
    state: &AppState,
    registry: &crate::vault::Registry,
    snapshot: &ConflictSnapshot,
) -> AppResult<()> {
    let sync = state.sync();
    let account = sync.account.as_ref().ok_or_else(conflict::stale)?;
    if sync.server_url.as_deref() != Some(snapshot.server_url.as_str())
        || account.user_id != snapshot.user_id
        || account.device_id != snapshot.device_id
        || !sync.vaults.get(&snapshot.vault_id).is_some_and(|link| {
            link.vault_id == snapshot.remote_id
                && link.base_revision == snapshot.revision
                && link.synced_sha256 == snapshot.remote_sha
                && copy_path(link).is_ok_and(|path| path == snapshot.copy_path)
        })
    {
        return Err(conflict::stale());
    }
    drop(sync);
    registry.check_generation(&snapshot.vault_id, snapshot.generation)?;
    clean_generation(registry, &snapshot.vault_id)?;
    if registry.path_of(&snapshot.vault_id)? != snapshot.path
        || registry.generation(&snapshot.copy_path.to_string_lossy()).ok() != snapshot.copy_generation
        || fs::canonicalize(&snapshot.copy_path).ok().as_ref() != Some(&snapshot.copy_path)
        || fs::canonicalize(&snapshot.path).ok().as_ref() != Some(&snapshot.path)
    {
        return Err(conflict::stale());
    }
    crate::fsutil::check_file(&snapshot.path, &snapshot.local_sha).map_err(|_| conflict::stale())?;
    crate::fsutil::check_file(&snapshot.copy_path, &snapshot.remote_sha).map_err(|_| conflict::stale())?;
    verify_distinct_files(&snapshot.path, &snapshot.copy_path)?;
    Ok(())
}

#[tauri::command]
pub async fn sync_conflict_preview(
    state: State<'_, AppState>,
    vault_id: String,
    remote_id: String,
    revision: i64,
) -> AppResult<ConflictPreview> {
    let _operation = state.sync_operation.lock().await;
    let mut link = conflict_link(&state, &vault_id)?;
    let (server_url, user_id, device_id) = {
        let sync = state.sync();
        let account = sync.account.as_ref().ok_or_else(conflict::stale)?;
        (
            sync.server_url.clone().ok_or_else(conflict::stale)?,
            account.user_id.clone(),
            account.device_id.clone(),
        )
    };
    if link.vault_id != remote_id || link.base_revision != revision {
        return Err(conflict::stale());
    }
    let (generation, path, key) = {
        let registry = state.registry();
        (
            clean_generation(&registry, &vault_id)?,
            registry.path_of(&vault_id)?,
            registry.key_of(&vault_id),
        )
    };
    let mut copy = copy_path(&link)?;
    let remote = match fs::read(&copy) {
        Ok(data) if sha256_hex(&data) == link.synced_sha256 => data,
        _ => {
            let client = client_of(&state)?.0;
            let recovered = engine::recover_conflict(&client, &path, &link).await?;
            let data = fs::read(&recovered)?;
            if sha256_hex(&data) != link.synced_sha256 {
                return Err(conflict::stale());
            }
            let registry = state.registry();
            registry.check_generation(&vault_id, generation)?;
            clean_generation(&registry, &vault_id)?;
            copy = recovered.canonicalize()?;
            let mut sync = state.sync();
            let mut next = sync.clone();
            link.conflict_copy = Some(copy.to_string_lossy().to_string());
            next.vaults.insert(vault_id.clone(), link.clone());
            state.persist_sync(&next)?;
            *sync = next;
            data
        }
    };
    // Не следуем за подменённой символьной ссылкой и не используем оригинал в качестве копии.
    if fs::canonicalize(&copy)? != copy {
        return Err(conflict::stale());
    }
    let local = fs::read(&path)?;
    let local_modified = fs::metadata(&path)?
        .modified()
        .ok()
        .map(chrono::DateTime::<chrono::Utc>::from);
    let local_sha = sha256_hex(&local);
    verify_distinct_files(&path, &copy)?;
    let copy_generation = state.registry().generation(&copy.to_string_lossy()).ok();
    let conflict::Comparison {
        changes,
        total,
        reason,
        local_valid,
        remote_valid,
    } = conflict::compare(&local, &remote, key);
    let snapshot = ConflictSnapshot {
        server_url,
        user_id,
        device_id,
        vault_id,
        remote_id,
        revision,
        generation,
        copy_generation,
        local_sha,
        path,
        copy_path: copy,
        remote_sha: link.synced_sha256,
        remote_valid,
    };
    let registry = state.registry();
    validate_snapshot(&state, &registry, &snapshot)?;
    let copy_path = snapshot.copy_path.to_string_lossy().to_string();
    let token = state
        .conflict_tokens
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .issue(snapshot);
    Ok(ConflictPreview {
        token,
        copy_path,
        local_modified,
        local_size: local.len(),
        remote_size: remote.len(),
        local_valid,
        remote_valid,
        changes,
        total,
        reason,
    })
}

#[tauri::command]
pub async fn sync_resolve(
    state: State<'_, AppState>,
    vault_id: String,
    use_remote: bool,
    token: String,
) -> AppResult<VaultSyncStatus> {
    let _operation = state.sync_operation.lock().await;
    let snapshot = state
        .conflict_tokens
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .take(&vault_id, &token)?;
    let link = conflict_link(&state, &vault_id)?;
    let (key, local) = {
        let registry = state.registry();
        validate_snapshot(&state, &registry, &snapshot)?;
        let local = fs::read(&snapshot.path)?;
        if sha256_hex(&local) != snapshot.local_sha {
            return Err(conflict::stale());
        }
        if registry
            .source_hash(&vault_id)?
            .is_some_and(|hash| hash != snapshot.local_sha)
        {
            return Err(AppError::new(
                "external_change",
                "Файл изменился. Откройте базу заново.",
            ));
        }
        (registry.key_of(&vault_id), local)
    };
    let (client, _) = client_of(&state)?;
    let validate = || validate_snapshot(&state, &state.registry(), &snapshot);
    let mut outcome =
        engine::resolve_choice_checked(&client, &snapshot.path, &link, key, use_remote, local, validate).await?;
    let mut registry = state.registry();
    validate_snapshot(&state, &registry, &snapshot)?;
    apply_download_locked(&mut registry, &vault_id, snapshot.generation, &mut outcome, state.backup_retention())?;
    finish_status(&state, &vault_id, outcome)
}

#[tauri::command]
pub async fn sync_keep_both(state: State<'_, AppState>, vault_id: String, token: String) -> AppResult<VaultSyncStatus> {
    let _operation = state.sync_operation.lock().await;
    let snapshot = state
        .conflict_tokens
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .take(&vault_id, &token)?;
    let copy_bytes = fs::read(&snapshot.copy_path)?;
    if sha256_hex(&copy_bytes) != snapshot.remote_sha {
        return Err(conflict::stale());
    }
    engine::check_kdbx(&copy_bytes)?;
    let key = state.registry().key_of(&vault_id);
    engine::reopen_conflict(&copy_bytes, key)?;
    let mut registry = state.registry();
    validate_snapshot(&state, &registry, &snapshot)?;
    // Вне сети проверка структуры не обнаружит ошибку содержимого,
    // которую уже выявило сравнение с ключом открытой базы.
    if !snapshot.remote_valid {
        return Err(AppError::new("sync_integrity", "Облачная копия не прошла проверку"));
    }
    let copy_id = snapshot.copy_path.to_string_lossy().to_string();
    if registry
        .source_hash(&vault_id)?
        .is_some_and(|hash| hash != snapshot.local_sha)
    {
        return Err(AppError::new(
            "external_change",
            "Файл изменился. Откройте базу заново.",
        ));
    }
    if snapshot.copy_generation.is_some() {
        clean_generation(&registry, &copy_id)?;
        if registry
            .source_hash(&copy_id)?
            .is_some_and(|hash| hash != snapshot.remote_sha)
        {
            return Err(conflict::stale());
        }
    }
    let mut sync = state.sync();
    if sync.vaults.contains_key(&copy_id)
        || sync.inactive.values().any(|links| links.contains_key(&copy_id))
        || sync
            .vaults
            .iter()
            .any(|(id, link)| id != &vault_id && link.vault_id == snapshot.remote_id)
    {
        return Err(AppError::invalid("Конфликтная копия или облачная база уже привязана"));
    }
    let mut next = sync.clone();
    let mut link = next.vaults.remove(&vault_id).ok_or_else(conflict::stale)?;
    link.conflict_copy = None;
    link.last_action = Some(SyncAction::KeptBoth.as_str().into());
    link.last_error = None;
    link.last_warning = None;
    link.merge = None;
    let status = status_from(&copy_id, &link);
    next.vaults.insert(copy_id.clone(), link);

    let added = snapshot.copy_generation.is_none();
    if added {
        registry.add(&snapshot.copy_path)?;
    }
    let persist_registry = |registry: &crate::vault::Registry| -> AppResult<()> {
        if let Some(path) = &state.store_path {
            crate::store::save_checked(path, &registry.paths())?;
        }
        Ok(())
    };
    let result = (|| {
        // Повторяем проверку после регистрации, непосредственно перед переносом привязки.
        let _local_lock = lock_conflict_file(&snapshot.path, &snapshot.local_sha)?;
        let _copy_lock = lock_conflict_file(&snapshot.copy_path, &snapshot.remote_sha)?;
        if added {
            persist_registry(&registry)?;
        }
        state.persist_sync(&next)
    })();
    if let Err(error) = result {
        if added {
            registry.remove(&copy_id)?;
            persist_registry(&registry)?;
        }
        return Err(error);
    }
    *sync = next;
    Ok(status)
}

/// Привязывает базу к облаку: текущий файл становится первой ревизией.
#[tauri::command]
pub async fn sync_link(state: State<'_, AppState>, vault_id: String) -> AppResult<VaultSyncStatus> {
    let _operation = state.sync_operation.lock().await;
    let (path, name) = {
        let registry = state.registry();
        clean_generation(&registry, &vault_id)?;
        (registry.path_of(&vault_id)?, registry.name_of(&vault_id))
    };
    if state.sync().vaults.contains_key(&vault_id) {
        return Err(AppError::invalid("База уже привязана к облаку"));
    }
    let (client, session) = client_of(&state)?;

    let data = fs::read(&path)?;
    engine::check_kdbx(&data)?;
    let sha = sha256_hex(&data);
    let remote = client
        .create_vault(data, &encrypt_name(&session, "vault", &name))
        .await?;

    let link = VaultSync {
        vault_id: remote.id,
        base_revision: remote.revision,
        synced_sha256: sha,
        name,
        last_action: Some(SyncAction::Pushed.as_str().to_string()),
        ..VaultSync::default()
    };

    let status = {
        let mut sync = state.sync();
        sync.vaults.insert(vault_id.clone(), link);
        state.persist_sync(&sync)?;
        status_from(&vault_id, sync.vaults.get(&vault_id).expect("только что добавлена"))
    };
    Ok(status)
}

/// Базы в облаке, которые ещё не привязаны ни к одному локальному файлу.
#[tauri::command]
pub async fn sync_remote_vaults(state: State<'_, AppState>) -> AppResult<Vec<RemoteVaultDto>> {
    let (client, session) = client_of(&state)?;
    let linked: Vec<String> = state.sync().vaults.values().map(|link| link.vault_id.clone()).collect();
    let vaults = client.list_vaults().await?;
    Ok(vaults
        .into_iter()
        .filter(|vault| !linked.contains(&vault.id))
        .map(|vault| RemoteVaultDto {
            name: decrypt_name(&session, "vault", &vault.name),
            id: vault.id,
            revision: vault.revision,
            size: vault.size,
        })
        .collect())
}

/// Привязывает локальный файл к существующей базе в облаке: файл заменяется
/// текущей ревизией сервера, прежнее содержимое сохраняется рядом.
#[tauri::command]
pub async fn sync_attach(
    state: State<'_, AppState>,
    vault_id: String,
    remote_id: String,
) -> AppResult<VaultSyncStatus> {
    let _operation = state.sync_operation.lock().await;
    let (path, key, name, generation) = {
        let registry = state.registry();
        (
            registry.path_of(&vault_id)?,
            registry.key_of(&vault_id),
            registry.name_of(&vault_id),
            clean_generation(&registry, &vault_id)?,
        )
    };
    if state.sync().vaults.contains_key(&vault_id) {
        return Err(AppError::invalid("База уже привязана к облаку"));
    }
    let (client, _) = client_of(&state)?;

    let mut outcome = engine::adopt(&client, &path, &remote_id, key).await?;
    apply_download(&state, &vault_id, generation, &mut outcome)?;
    let engine::SyncOutcome {
        base_revision,
        synced_sha256,
        ..
    } = outcome;

    let link = VaultSync {
        vault_id: remote_id,
        base_revision,
        synced_sha256,
        name,
        last_action: Some(SyncAction::Pulled.as_str().to_string()),
        ..VaultSync::default()
    };
    let status = {
        let mut sync = state.sync();
        sync.vaults.insert(vault_id.clone(), link);
        state.persist_sync(&sync)?;
        status_from(&vault_id, sync.vaults.get(&vault_id).expect("только что добавлена"))
    };
    Ok(status)
}

/// Отвязывает базу от облака. Локальный файл остаётся на месте.
#[tauri::command]
pub async fn sync_unlink(state: State<'_, AppState>, vault_id: String, delete_remote: bool) -> AppResult<()> {
    let _operation = state.sync_operation.lock().await;
    let remote_id = state
        .sync()
        .vaults
        .get(&vault_id)
        .map(|link| link.vault_id.clone())
        .ok_or_else(|| AppError::new("sync_not_linked", "База не привязана к облаку"))?;

    if delete_remote {
        client_of(&state)?.0.delete_vault(&remote_id).await?;
    }

    let mut sync = state.sync();
    state
        .conflict_tokens
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .forget(&vault_id);
    sync.vaults.remove(&vault_id);
    state.persist_sync(&sync)?;
    Ok(())
}

#[tauri::command]
pub async fn sync_now(state: State<'_, AppState>, vault_id: String) -> AppResult<VaultSyncStatus> {
    let _operation = state.sync_operation.lock().await;
    run_sync(&state, &vault_id, None).await
}

fn matches_account(sync: &crate::sync::state::SyncState, server_url: &str, user_id: &str) -> bool {
    sync.server_url.as_deref() == Some(server_url)
        && sync.account.as_ref().is_some_and(|account| account.user_id == user_id)
}

/// Проверяет номера ревизий одним запросом, не блокируя ручные операции
/// синхронизации и не изменяя базы. Устаревший ответ не применяется после смены аккаунта.
#[tauri::command]
pub async fn sync_check_updates(
    state: State<'_, AppState>,
    server_url: String,
    user_id: String,
) -> AppResult<Vec<VaultSyncStatus>> {
    let (client, links, device_id) = {
        let _operation = state.sync_operation.lock().await;
        {
            let sync = state.sync();
            if sync.vaults.is_empty() || !matches_account(&sync, &server_url, &user_id) {
                return Ok(vec![]);
            }
        }
        let client = client_of(&state)?.0;
        let sync = state.sync();
        let device_id = sync.account.as_ref().map(|account| account.device_id.clone());
        (client, sync.vaults.clone(), device_id)
    };

    let result = client.list_vaults().await;
    let _operation = state.sync_operation.lock().await;
    let mut sync = state.sync();
    if !matches_account(&sync, &server_url, &user_id)
        || sync.account.as_ref().map(|account| &account.device_id) != device_id.as_ref()
    {
        return Ok(vec![]);
    }
    let checked_at = chrono::Utc::now();
    let mut statuses = Vec::new();
    for (id, link) in &mut sync.vaults {
        let Some(old) = links.get(id) else { continue };
        // Ручная синхронизация или изменение привязки могли завершиться во время запроса.
        if old.vault_id != link.vault_id
            || old.base_revision != link.base_revision
            || old.last_checked_at != link.last_checked_at
        {
            continue;
        }
        match &result {
            Ok(remote) => {
                link.last_checked_at = Some(checked_at);
                link.remote_revision = remote
                    .iter()
                    .find(|vault| vault.id == link.vault_id)
                    .map(|vault| vault.revision);
                link.last_check_error = match link.remote_revision {
                    None => Some("База недоступна на сервере".into()),
                    Some(revision) if revision < link.base_revision => {
                        Some("Ревизия на сервере старше локальной. Проверьте состояние облака.".into())
                    }
                    _ => None,
                };
            }
            Err(error) => {
                link.last_check_error = Some(error.message.clone());
            }
        }
        statuses.push(status_from(id, link));
    }
    state.persist_sync(&sync)?;
    Ok(statuses)
}

/// Получает новую версию. Адрес и аккаунт сверяются после ожидания мьютекса,
/// поэтому запоздавший запрос не может применить обновление другой учётной записи.
#[tauri::command]
pub async fn sync_background(
    state: State<'_, AppState>,
    vault_id: String,
    server_url: String,
    user_id: String,
    remote_id: String,
    revision: i64,
) -> AppResult<Option<VaultSyncStatus>> {
    let _operation = state.sync_operation.lock().await;
    {
        let sync = state.sync();
        if !matches_account(&sync, &server_url, &user_id)
            || !sync
                .vaults
                .get(&vault_id)
                .is_some_and(|link| link.vault_id == remote_id && link.base_revision == revision)
        {
            return Ok(None);
        }
    }
    run_sync_with_mode(&state, &vault_id, None, true).await.map(Some)
}

/// Синхронизирует все привязанные базы. Ошибка одной базы не отменяет остальные.
#[tauri::command]
pub async fn sync_all(state: State<'_, AppState>) -> AppResult<Vec<VaultSyncStatus>> {
    let _operation = state.sync_operation.lock().await;
    let ids: Vec<String> = state.sync().vaults.keys().cloned().collect();
    let mut statuses = Vec::with_capacity(ids.len());
    for id in ids {
        match run_sync(&state, &id, None).await {
            Ok(status) => statuses.push(status),
            Err(error) => {
                let link = state.sync().vaults.get(&id).cloned();
                if let Some(link) = link {
                    let mut status = status_from(&id, &link);
                    status.last_action = None;
                    status.last_error = Some(error.message);
                    statuses.push(status);
                }
            }
        }
    }
    Ok(statuses)
}

#[tauri::command]
pub async fn sync_revisions(state: State<'_, AppState>, vault_id: String) -> AppResult<Vec<RemoteRevision>> {
    let remote_id = state
        .sync()
        .vaults
        .get(&vault_id)
        .map(|link| link.vault_id.clone())
        .ok_or_else(|| AppError::new("sync_not_linked", "База не привязана к облаку"))?;
    client_of(&state)?.0.revisions(&remote_id).await
}

/// Восстанавливает ревизию на сервере и подтягивает результат локально.
#[tauri::command]
pub async fn sync_restore(state: State<'_, AppState>, vault_id: String, revision: i64) -> AppResult<VaultSyncStatus> {
    let _operation = state.sync_operation.lock().await;
    let remote_id = state
        .sync()
        .vaults
        .get(&vault_id)
        .map(|link| link.vault_id.clone())
        .ok_or_else(|| AppError::new("sync_not_linked", "База не привязана к облаку"))?;
    let generation = clean_generation(&state.registry(), &vault_id)?;
    let link = state
        .sync()
        .vaults
        .get(&vault_id)
        .cloned()
        .ok_or_else(|| AppError::invalid("База не привязана"))?;
    if link.conflict_copy.is_some() {
        return Err(AppError::invalid("Сначала разрешите конфликт версий"));
    }
    crate::fsutil::check_file(Path::new(&vault_id), &link.synced_sha256)?;
    let client = client_of(&state)?.0;
    client.restore(&remote_id, revision).await?;
    run_sync(&state, &vault_id, Some(generation)).await
}

async fn run_sync(state: &AppState, vault_id: &str, expected: Option<uuid::Uuid>) -> AppResult<VaultSyncStatus> {
    run_sync_with_mode(state, vault_id, expected, false).await
}

async fn run_sync_with_mode(
    state: &AppState,
    vault_id: &str,
    expected: Option<uuid::Uuid>,
    incoming_only: bool,
) -> AppResult<VaultSyncStatus> {
    let result = sync_attempt(state, vault_id, expected, incoming_only).await;
    if let Err(error) = &result {
        let mut sync = state.sync();
        if let Some(entry) = sync.vaults.get_mut(vault_id) {
            entry.last_action = None;
            entry.last_error = Some(error.message.clone());
            entry.last_warning = None;
            entry.merge = None;
            let _ = state.persist_sync(&sync);
        }
    }
    result
}

async fn sync_attempt(
    state: &AppState,
    vault_id: &str,
    expected: Option<uuid::Uuid>,
    incoming_only: bool,
) -> AppResult<VaultSyncStatus> {
    let (path, key, dirty, generation) = {
        let registry = state.registry();
        if let Some(expected) = expected {
            registry.check_generation(vault_id, expected)?;
        }
        (
            registry.path_of(vault_id)?,
            registry.key_of(vault_id),
            registry.is_dirty(vault_id),
            registry.generation(vault_id)?,
        )
    };
    let link = state
        .sync()
        .vaults
        .get(vault_id)
        .cloned()
        .ok_or_else(|| AppError::new("sync_not_linked", "База не привязана к облаку"))?;
    let (client, _) = client_of(state)?;

    let outcome = if incoming_only {
        engine::sync_incoming(&client, &path, &link, key, dirty).await?
    } else {
        engine::sync(&client, &path, &link, key, dirty).await?
    };
    finish_sync(state, vault_id, generation, outcome)
}

fn finish_sync(
    state: &AppState,
    vault_id: &str,
    generation: uuid::Uuid,
    mut outcome: engine::SyncOutcome,
) -> AppResult<VaultSyncStatus> {
    apply_download(state, vault_id, generation, &mut outcome)?;
    finish_status(state, vault_id, outcome)
}

fn finish_status(state: &AppState, vault_id: &str, outcome: engine::SyncOutcome) -> AppResult<VaultSyncStatus> {
    let engine::SyncOutcome {
        action,
        base_revision,
        synced_sha256,
        merge,
        conflict_copy,
        warnings,
        ..
    } = outcome;

    let mut sync = state.sync();
    let mut next = sync.clone();
    let entry = next
        .vaults
        .get_mut(vault_id)
        .ok_or_else(|| AppError::new("sync_not_linked", "База не привязана к облаку"))?;
    entry.base_revision = base_revision;
    entry.synced_sha256 = synced_sha256;
    entry.last_action = Some(action.as_str().to_string());
    entry.last_error = None;
    entry.last_warning = (!warnings.is_empty()).then(|| warnings.join("; "));
    entry.merge = merge;
    entry.conflict_copy = conflict_copy.map(|path| path.to_string_lossy().to_string());
    if matches!(
        action,
        SyncAction::Pulled | SyncAction::Pushed | SyncAction::Merged | SyncAction::UpToDate
    ) {
        entry.last_checked_at = Some(chrono::Utc::now());
        entry.last_check_error = None;
        entry.remote_revision = Some(base_revision);
    }
    let status = status_from(vault_id, entry);
    state.persist_sync(&next)?;
    *sync = next;
    Ok(status)
}

/// Путь к файлу состояния синхронизации в папке конфигурации приложения.
pub fn state_path(config_dir: &Path) -> PathBuf {
    crate::sync::state::default_path(config_dir)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        dto::EntryInput,
        vault::{Registry, create_database},
    };

    #[test]
    fn download_cannot_reopen_locked_vault_or_erase_later_edits() {
        for lock in [true, false] {
            let dir = tempfile::tempdir().unwrap();
            let path = dir.path().join("vault.kdbx");
            let (open, local) = create_database("initial", "fixture").unwrap();
            fs::write(&path, &local).unwrap();
            let state = AppState::new(Registry::default(), None);
            let id = state.registry().install_new(path.clone(), open).unwrap().id;
            let started = state.registry().generation(&id).unwrap();
            let (new, bytes) = create_database("download", "fixture").unwrap();
            let mut outcome = engine::SyncOutcome {
                replacement: Some((sha256_hex(&local), bytes.clone())),
                reopened: Some(new),
                reload_failed: false,
                action: SyncAction::Pulled,
                base_revision: 2,
                synced_sha256: sha256_hex(&bytes),
                merge: None,
                conflict_copy: None,
                backup: None,
                warnings: vec![],
            };
            if lock {
                state.registry().lock_all();
            } else {
                let root = state.registry().snapshot(&id).unwrap().root.id;
                state
                    .registry()
                    .create_entry(&id, &root, &EntryInput::default())
                    .unwrap();
            }
            assert_eq!(
                apply_download(&state, &id, started, &mut outcome).unwrap_err().code,
                "stale"
            );
            assert_eq!(state.registry().list()[0].locked, lock);
            assert_eq!(state.registry().is_dirty(&id), !lock);
            assert_eq!(fs::read(path).unwrap(), local);
        }
    }

    #[test]
    fn transport_requires_tls_except_loopback() {
        for url in [
            "http://sync.example.com",
            "http://localhost.example.com",
            "http://localhost@sync.example.com",
            "https://user@sync.example.com",
        ] {
            assert!(SyncClient::new(url, None).is_err());
        }
        for url in [
            "http://localhost:8787",
            "http://127.0.0.1:8787",
            "http://[::1]:8787",
            "https://sync.example.com",
        ] {
            assert!(SyncClient::new(url, None).is_ok());
        }
    }
}
