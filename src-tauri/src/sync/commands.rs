//! Команды Tauri для облачной синхронизации.

use std::fs;
use std::path::{Path, PathBuf};

use serde::Serialize;
use tauri::State;

use crate::error::{AppError, AppResult};
use crate::sync::client::{RemoteRevision, SyncClient};
use crate::sync::engine::{self, MergeReport, SyncAction};
use crate::sync::sha256_hex;
use crate::sync::state::{SyncState, VaultSync};
use crate::AppState;

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SyncConfigInfo {
    pub server_url: Option<String>,
    pub has_token: bool,
    pub device_id: String,
    pub vaults: Vec<VaultSyncStatus>,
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
}

fn client_from(state: &SyncState) -> AppResult<SyncClient> {
    let url = state
        .server_url
        .as_deref()
        .filter(|url| !url.is_empty())
        .ok_or_else(|| AppError::new("sync_not_configured", "Сервер синхронизации не настроен"))?;
    let token = state
        .token
        .as_deref()
        .filter(|token| !token.is_empty())
        .ok_or_else(|| AppError::new("sync_not_configured", "Не задан токен сервера"))?;
    SyncClient::new(url, token, &state.device_id)
}

fn status_from(vault_id: &str, link: &VaultSync) -> VaultSyncStatus {
    let local_sha = fs::read(Path::new(vault_id)).ok().map(|data| sha256_hex(&data));
    VaultSyncStatus {
        vault_id: vault_id.to_string(),
        remote_id: Some(link.vault_id.clone()),
        name: Some(link.name.clone()),
        revision: Some(link.base_revision),
        local_changed: local_sha.is_some_and(|sha| sha != link.synced_sha256),
        last_action: link.last_action.clone(),
        last_error: link.last_error.clone(),
        last_warning: link.last_warning.clone(),
        merge: link.merge.clone(),
        conflict_copy: link.conflict_copy.clone(),
    }
}

fn normalize_url(url: &str) -> AppResult<String> {
    let trimmed = url.trim().trim_end_matches('/');
    let lower = trimmed.to_ascii_lowercase();
    if !(lower.starts_with("https://") || lower.starts_with("http://"))
        || trimmed.chars().any(|c| c.is_control() || c.is_whitespace())
    {
        return Err(AppError::invalid("Адрес сервера должен начинаться с http:// или https://"));
    }
    Ok(trimmed.to_string())
}

#[tauri::command]
pub fn sync_config(state: State<'_, AppState>) -> SyncConfigInfo {
    let sync = state.sync();
    SyncConfigInfo {
        server_url: sync.server_url.clone(),
        has_token: sync.token.as_deref().is_some_and(|token| !token.is_empty()),
        device_id: sync.device_id.clone(),
        vaults: sync
            .vaults
            .iter()
            .map(|(id, link)| status_from(id, link))
            .collect(),
    }
}

/// Сохраняет адрес и токен сервера, предварительно проверив, что он отвечает
/// и принимает токен.
#[tauri::command]
pub async fn sync_set_server(state: State<'_, AppState>, url: String, token: String) -> AppResult<SyncConfigInfo> {
    let url = normalize_url(&url)?;
    let token = token.trim().to_string();
    if token.is_empty() {
        return Err(AppError::invalid("Укажите токен сервера"));
    }

    let device_id = state.sync().device_id.clone();
    let client = SyncClient::new(&url, &token, &device_id)?;
    client.health().await?;
    client.list_vaults().await?;

    {
        let mut sync = state.sync();
        sync.server_url = Some(url);
        sync.token = Some(token);
        state.persist_sync(&sync)?;
    }
    Ok(sync_config(state))
}

/// Привязывает базу к облаку: текущий файл становится первой ревизией.
#[tauri::command]
pub async fn sync_link(state: State<'_, AppState>, vault_id: String) -> AppResult<VaultSyncStatus> {
    let (path, name) = {
        let registry = state.registry();
        (registry.path_of(&vault_id)?, registry.name_of(&vault_id))
    };
    if state.sync().vaults.contains_key(&vault_id) {
        return Err(AppError::invalid("База уже привязана к облаку"));
    }

    let client = client_from(&state.sync())?;
    let data = fs::read(&path)?;
    let sha = sha256_hex(&data);
    let remote = client.create_vault(data, &name).await?;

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

/// Базы на сервере, которые ещё не привязаны ни к одному локальному файлу.
#[tauri::command]
pub async fn sync_remote_vaults(state: State<'_, AppState>) -> AppResult<Vec<crate::sync::client::RemoteVault>> {
    let (client, linked) = {
        let sync = state.sync();
        (
            client_from(&sync)?,
            sync.vaults.values().map(|link| link.vault_id.clone()).collect::<Vec<_>>(),
        )
    };
    let vaults = client.list_vaults().await?;
    Ok(vaults.into_iter().filter(|vault| !linked.contains(&vault.id)).collect())
}

/// Привязывает локальный файл к существующей базе в облаке: файл заменяется
/// текущей ревизией сервера, прежнее содержимое сохраняется рядом.
#[tauri::command]
pub async fn sync_attach(state: State<'_, AppState>, vault_id: String, remote_id: String) -> AppResult<VaultSyncStatus> {
    let (path, key, name) = {
        let registry = state.registry();
        (
            registry.path_of(&vault_id)?,
            registry.key_of(&vault_id),
            registry.name_of(&vault_id),
        )
    };
    if state.sync().vaults.contains_key(&vault_id) {
        return Err(AppError::invalid("База уже привязана к облаку"));
    }
    let client = client_from(&state.sync())?;

    let outcome = engine::adopt(&client, &path, &remote_id, key).await?;
    let engine::SyncOutcome {
        base_revision,
        synced_sha256,
        reopened,
        reload_failed,
        ..
    } = outcome;

    {
        let mut registry = state.registry();
        if let Some(open) = reopened {
            registry.install(&vault_id, open)?;
        } else if reload_failed {
            registry.lock(&vault_id)?;
        }
    }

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
    let remote_id = state
        .sync()
        .vaults
        .get(&vault_id)
        .map(|link| link.vault_id.clone())
        .ok_or_else(|| AppError::new("sync_not_linked", "База не привязана к облаку"))?;

    if delete_remote {
        let client = client_from(&state.sync())?;
        client.delete_vault(&remote_id).await?;
    }

    let mut sync = state.sync();
    sync.vaults.remove(&vault_id);
    state.persist_sync(&sync)?;
    Ok(())
}

#[tauri::command]
pub async fn sync_now(state: State<'_, AppState>, vault_id: String) -> AppResult<VaultSyncStatus> {
    run_sync(&state, &vault_id).await
}

/// Синхронизирует все привязанные базы. Ошибка одной базы не отменяет остальные.
#[tauri::command]
pub async fn sync_all(state: State<'_, AppState>) -> AppResult<Vec<VaultSyncStatus>> {
    let ids: Vec<String> = state.sync().vaults.keys().cloned().collect();
    let mut statuses = Vec::with_capacity(ids.len());
    for id in ids {
        match run_sync(&state, &id).await {
            Ok(status) => statuses.push(status),
            Err(_) => {
                let sync = state.sync();
                if let Some(link) = sync.vaults.get(&id) {
                    statuses.push(status_from(&id, link));
                }
            }
        }
    }
    Ok(statuses)
}

#[tauri::command]
pub async fn sync_revisions(state: State<'_, AppState>, vault_id: String) -> AppResult<Vec<RemoteRevision>> {
    let (client, remote_id) = {
        let sync = state.sync();
        let remote_id = sync
            .vaults
            .get(&vault_id)
            .map(|link| link.vault_id.clone())
            .ok_or_else(|| AppError::new("sync_not_linked", "База не привязана к облаку"))?;
        (client_from(&sync)?, remote_id)
    };
    client.revisions(&remote_id).await
}

/// Восстанавливает ревизию на сервере и подтягивает результат локально.
#[tauri::command]
pub async fn sync_restore(state: State<'_, AppState>, vault_id: String, revision: i64) -> AppResult<VaultSyncStatus> {
    let (client, remote_id) = {
        let sync = state.sync();
        let remote_id = sync
            .vaults
            .get(&vault_id)
            .map(|link| link.vault_id.clone())
            .ok_or_else(|| AppError::new("sync_not_linked", "База не привязана к облаку"))?;
        (client_from(&sync)?, remote_id)
    };
    client.restore(&remote_id, revision).await?;
    run_sync(&state, &vault_id).await
}

async fn run_sync(state: &AppState, vault_id: &str) -> AppResult<VaultSyncStatus> {
    let (path, key, dirty) = {
        let registry = state.registry();
        (
            registry.path_of(vault_id)?,
            registry.key_of(vault_id),
            registry.is_dirty(vault_id),
        )
    };
    let (client, link) = {
        let sync = state.sync();
        let link = sync
            .vaults
            .get(vault_id)
            .cloned()
            .ok_or_else(|| AppError::new("sync_not_linked", "База не привязана к облаку"))?;
        (client_from(&sync)?, link)
    };

    let outcome = match engine::sync(&client, &path, &link, key, dirty).await {
        Ok(outcome) => outcome,
        Err(error) => {
            let mut sync = state.sync();
            if let Some(entry) = sync.vaults.get_mut(vault_id) {
                entry.last_error = Some(error.message.clone());
                entry.last_warning = None;
                let _ = state.persist_sync(&sync);
            }
            return Err(error);
        }
    };

    let engine::SyncOutcome {
        action,
        base_revision,
        synced_sha256,
        reopened,
        reload_failed,
        merge,
        conflict_copy,
        warnings,
        ..
    } = outcome;

    {
        let mut registry = state.registry();
        if let Some(open) = reopened {
            registry.install(vault_id, open)?;
        } else if reload_failed {
            // Мастер-пароль новой ревизии другой: открытая база больше не соответствует файлу.
            registry.lock(vault_id)?;
        }
    }

    let mut sync = state.sync();
    let entry = sync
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
    let status = status_from(vault_id, entry);
    state.persist_sync(&sync)?;
    Ok(status)
}

/// Путь к файлу состояния синхронизации в папке конфигурации приложения.
pub fn state_path(config_dir: &Path) -> PathBuf {
    crate::sync::state::default_path(config_dir)
}
