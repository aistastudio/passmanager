//! Движок синхронизации одной базы.
//!
//! Логика не зависит от Tauri: на входе — клиент сервера, путь к файлу и
//! привязка, на выходе — что сделано и каким должно стать локальное состояние.

use std::fs;
use std::path::{Path, PathBuf};

use chrono::Local;
use keepass::db::Database;
use keepass::db::merge::{MergeEventTarget, MergeEventType, MergeLog};
use keepass::{DatabaseKey, DatabaseVersion, CURRENT_TARGET_DATABASE_VERSION};
use serde::{Deserialize, Serialize};

use crate::error::{AppError, AppResult};
use crate::fsutil::write_atomic;
use crate::sync::client::{IfMatch, PushOutcome, RemoteVault, SyncClient};
use crate::sync::sha256_hex;
use crate::sync::state::VaultSync;
use crate::vault::OpenVault;

/// Сколько раз повторяем слияние, если за время работы на сервере появилась
/// ещё одна ревизия.
const MERGE_ATTEMPTS: usize = 3;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum SyncAction {
    /// Локальный файл и сервер совпадают.
    UpToDate,
    /// Локальные изменения отправлены.
    Pushed,
    /// Получена новая ревизия, файл заменён.
    Pulled,
    /// Конфликт разрешён слиянием.
    Merged,
    /// Конфликт разрешён сохранением обеих версий.
    KeptBoth,
    /// Синхронизация отложена (есть несохранённые изменения).
    Skipped,
}

impl SyncAction {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::UpToDate => "upToDate",
            Self::Pushed => "pushed",
            Self::Pulled => "pulled",
            Self::Merged => "merged",
            Self::KeptBoth => "keptBoth",
            Self::Skipped => "skipped",
        }
    }
}

/// Итог слияния для показа пользователю.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MergeReport {
    pub entries_created: usize,
    pub entries_updated: usize,
    pub entries_deleted: usize,
    pub entries_moved: usize,
    pub groups_changed: usize,
    pub other_changes: usize,
    pub warnings: Vec<String>,
}

/// Итог синхронизации. `Debug` намеренно не реализован: внутри расшифрованная база.
pub struct SyncOutcome {
    pub action: SyncAction,
    /// Ревизия сервера, соответствующая локальному файлу после синхронизации.
    pub base_revision: i64,
    /// SHA-256 локального файла, соответствующего `base_revision`.
    pub synced_sha256: String,
    /// Расшифрованная база для приложения, если файл заменён и ключ подошёл.
    pub reopened: Option<OpenVault>,
    /// Файл заменён, но ключ к новой ревизии не подошёл: базу нужно заблокировать.
    pub reload_failed: bool,
    pub merge: Option<MergeReport>,
    /// Путь к копии удалённой версии при разрешении конфликта «сохранить обе».
    pub conflict_copy: Option<PathBuf>,
    /// Путь к резервной копии файла, сделанной перед заменой.
    pub backup: Option<PathBuf>,
    pub warnings: Vec<String>,
}

impl SyncOutcome {
    fn unchanged(action: SyncAction, link: &VaultSync) -> Self {
        Self {
            action,
            base_revision: link.base_revision,
            synced_sha256: link.synced_sha256.clone(),
            reopened: None,
            reload_failed: false,
            merge: None,
            conflict_copy: None,
            backup: None,
            warnings: Vec::new(),
        }
    }
}

/// Синхронизирует базу с сервером.
///
/// `key` — ключ открытой базы (нужен для слияния и для перечитывания файла),
/// `dirty` — есть ли в приложении несохранённые изменения.
pub async fn sync(
    client: &SyncClient,
    path: &Path,
    link: &VaultSync,
    key: Option<DatabaseKey>,
    dirty: bool,
) -> AppResult<SyncOutcome> {
    if dirty {
        // Несохранённые изменения ещё не в файле: отправлять нечего, а заменять файл нельзя.
        return Ok(SyncOutcome::unchanged(SyncAction::Skipped, link));
    }

    let local = fs::read(path)?;
    let local_sha = sha256_hex(&local);
    let remote = client.get_vault(&link.vault_id).await?;

    let local_changed = local_sha != link.synced_sha256;
    let remote_changed = remote.revision != link.base_revision;

    if !remote_changed {
        if !local_changed {
            return Ok(SyncOutcome::unchanged(SyncAction::UpToDate, link));
        }
        return push(
            client,
            path,
            link,
            key,
            local,
            local_sha,
            IfMatch::Revision(link.base_revision),
        )
        .await;
    }

    if !local_changed {
        if remote.sha256 == local_sha {
            // Другое устройство загрузило то же содержимое: файл менять не нужно.
            return Ok(SyncOutcome {
                action: SyncAction::UpToDate,
                base_revision: remote.revision,
                synced_sha256: local_sha,
                ..SyncOutcome::unchanged(SyncAction::UpToDate, link)
            });
        }
        return pull(client, path, link, key, &remote).await;
    }

    resolve_conflict(client, path, link, key, local, local_sha).await
}

/// Подключает локальный файл к уже существующей базе в облаке: скачивает
/// текущую ревизию и заменяет ею локальный файл (с резервной копией).
pub async fn adopt(
    client: &SyncClient,
    path: &Path,
    remote_id: &str,
    key: Option<DatabaseKey>,
) -> AppResult<SyncOutcome> {
    let remote = client.get_vault(remote_id).await?;
    let (revision, data) = client.download(remote_id, None).await?;
    if sha256_hex(&data) != remote.sha256 {
        return Err(AppError::new(
            "sync_integrity",
            "Скачанная ревизия не совпала с метаданными сервера",
        ));
    }

    let current = fs::read(path).ok();
    let unchanged = current.as_deref().is_some_and(|current| current == data.as_slice());
    let backup = match &current {
        Some(current) if !unchanged => Some(backup_file(path, current)?),
        _ => None,
    };
    if !unchanged {
        write_atomic(path, &data)?;
    }

    let (reopened, reload_failed) = reopen(&data, key);
    Ok(SyncOutcome {
        action: SyncAction::Pulled,
        base_revision: revision,
        synced_sha256: sha256_hex(&data),
        reopened,
        reload_failed,
        merge: None,
        conflict_copy: None,
        backup,
        warnings: Vec::new(),
    })
}

async fn push(
    client: &SyncClient,
    path: &Path,
    link: &VaultSync,
    key: Option<DatabaseKey>,
    local: Vec<u8>,
    local_sha: String,
    if_match: IfMatch,
) -> AppResult<SyncOutcome> {
    match client.upload(&link.vault_id, local.clone(), if_match).await? {
        PushOutcome::Created(vault) => Ok(SyncOutcome {
            action: SyncAction::Pushed,
            base_revision: vault.revision,
            synced_sha256: local_sha,
            ..SyncOutcome::unchanged(SyncAction::Pushed, link)
        }),
        PushOutcome::Conflict { .. } => resolve_conflict(client, path, link, key, local, local_sha).await,
    }
}

async fn pull(
    client: &SyncClient,
    path: &Path,
    link: &VaultSync,
    key: Option<DatabaseKey>,
    remote: &RemoteVault,
) -> AppResult<SyncOutcome> {
    let (revision, data) = client.download(&link.vault_id, None).await?;
    if sha256_hex(&data) != remote.sha256 {
        return Err(AppError::new(
            "sync_integrity",
            "Скачанная ревизия не совпала с метаданными сервера",
        ));
    }

    let current = fs::read(path)?;
    let backup = backup_file(path, &current)?;
    write_atomic(path, &data)?;

    let (reopened, reload_failed) = reopen(&data, key);
    Ok(SyncOutcome {
        action: SyncAction::Pulled,
        base_revision: revision,
        synced_sha256: sha256_hex(&data),
        reopened,
        reload_failed,
        merge: None,
        conflict_copy: None,
        backup: Some(backup),
        warnings: Vec::new(),
    })
}

/// Разрешает конфликт: файл изменён и локально, и на сервере.
///
/// Порядок важен для сохранности правок. Сначала слияние выполняется локально,
/// и только затем на сервер отправляются обе версии: локальная (чтобы она
/// осталась в истории) и результат слияния. Если слияние невозможно, на сервер
/// ничего не отправляется, а удалённая версия сохраняется рядом с локальной.
async fn resolve_conflict(
    client: &SyncClient,
    path: &Path,
    link: &VaultSync,
    key: Option<DatabaseKey>,
    local: Vec<u8>,
    local_sha: String,
) -> AppResult<SyncOutcome> {
    for _ in 0..MERGE_ATTEMPTS {
        let (remote_revision, remote_data) = client.download(&link.vault_id, None).await?;

        let Some(key) = key.clone() else {
            return keep_both(
                path,
                &remote_data,
                remote_revision,
                "База заблокирована: для слияния её нужно открыть",
            );
        };

        let merged = match merge(&local, &remote_data, &key) {
            Ok(merged) => merged,
            Err(reason) => return keep_both(path, &remote_data, remote_revision, &reason),
        };
        let Merged {
            data: merged_data,
            sha: merged_sha,
            db: merged_db,
            log,
        } = merged;

        // Обе исходные версии остаются в истории сервера: сначала локальная.
        let pushed = match client
            .upload(&link.vault_id, local.clone(), IfMatch::Revision(remote_revision))
            .await
        {
            Ok(PushOutcome::Created(vault)) => vault,
            // Пока шло слияние, на сервере появилась ещё одна ревизия: сливаем заново.
            Ok(PushOutcome::Conflict { .. }) => continue,
            // Сервер не изменён — состояние остаётся согласованным.
            Err(error) => return Err(error),
        };

        let upload = client
            .upload(
                &link.vault_id,
                merged_data.clone(),
                IfMatch::Revision(pushed.revision),
            )
            .await;

        match upload {
            Ok(PushOutcome::Created(vault)) => {
                let backup = backup_file(path, &local)?;
                write_atomic(path, &merged_data)?;
                return Ok(SyncOutcome {
                    action: SyncAction::Merged,
                    base_revision: vault.revision,
                    synced_sha256: merged_sha,
                    reopened: Some(OpenVault { db: merged_db, key }),
                    reload_failed: false,
                    merge: Some(report(&log)),
                    conflict_copy: None,
                    backup: Some(backup),
                    warnings: log.warnings.clone(),
                });
            }
            // Кто-то успел загрузить ещё одну ревизию — начинаем заново с новой версией.
            Ok(PushOutcome::Conflict { .. }) => continue,
            Err(error) => {
                // Локальная версия уже в истории сервера, а результат слияния записан на диск.
                // synced_sha256 указывает на локальную версию (ревизию pushed.revision),
                // поэтому следующая синхронизация отправит слитый файл как новую ревизию.
                let backup = backup_file(path, &local)?;
                write_atomic(path, &merged_data)?;
                return Ok(SyncOutcome {
                    action: SyncAction::Merged,
                    base_revision: pushed.revision,
                    synced_sha256: local_sha,
                    reopened: Some(OpenVault { db: merged_db, key }),
                    reload_failed: false,
                    merge: Some(report(&log)),
                    conflict_copy: None,
                    backup: Some(backup),
                    warnings: vec![format!(
                        "Не удалось отправить слитую версию ({}). Она сохранена локально и будет отправлена при следующей синхронизации.",
                        error.message
                    )],
                });
            }
        }
    }

    let (remote_revision, remote_data) = client.download(&link.vault_id, None).await?;
    keep_both(
        path,
        &remote_data,
        remote_revision,
        "Слишком много одновременных изменений",
    )
}

/// Запасной путь: локальная версия остаётся основной, удалённая сохраняется рядом.
/// На сервер ничего не отправляется: `base_revision` — ревизия удалённой версии,
/// поэтому следующая синхронизация отправит локальный файл как новую ревизию.
fn keep_both(
    path: &Path,
    remote_data: &[u8],
    base_revision: i64,
    reason: &str,
) -> AppResult<SyncOutcome> {
    let copy = conflict_copy_path(path)?;
    write_atomic(&copy, remote_data)?;

    Ok(SyncOutcome {
        action: SyncAction::KeptBoth,
        base_revision,
        synced_sha256: sha256_hex(remote_data),
        reopened: None,
        reload_failed: false,
        merge: None,
        conflict_copy: Some(copy),
        backup: None,
        warnings: vec![reason.to_string()],
    })
}

/// Результат слияния двух версий.
struct Merged {
    data: Vec<u8>,
    sha: String,
    db: Database,
    log: MergeLog,
}

/// Сливает локальную и удалённую версии одним ключом. Ошибка возвращается
/// текстом: он показывается пользователю как причина перехода к «сохранить обе».
fn merge(local: &[u8], remote: &[u8], key: &DatabaseKey) -> Result<Merged, String> {
    let mut base = open_db(local, key)
        .map_err(|error| format!("Не удалось расшифровать локальную версию: {}", error.message))?;
    let other = open_db(remote, key)
        .map_err(|_| "У версий разные мастер-пароли: автоматическое слияние невозможно".to_string())?;

    // Слияние в keepass паникует, если корневые группы не совпадают, а в релизной
    // сборке паника обрывает процесс. Проверяем заранее: это две версии одной базы или нет.
    if base.root().id().uuid() != other.root().id().uuid() {
        return Err("У версий разные корневые группы: это не две версии одной базы, автоматическое слияние невозможно".to_string());
    }

    let log = base
        .merge(&other)
        .map_err(|error| format!("Не удалось выполнить слияние: {error}"))?;

    prepare_for_save(&mut base).map_err(|error| error.message)?;
    let mut data = Vec::new();
    base.save(&mut data, key.clone())
        .map_err(|error| format!("Не удалось сохранить результат слияния: {error}"))?;

    Ok(Merged {
        sha: sha256_hex(&data),
        data,
        db: base,
        log,
    })
}

/// Результат слияния всегда сохраняется в KDBX 4.1: версию 4.0 обновляем,
/// KDBX 3.x конвертируем — так же, как при «Сохранить как…». Иначе файл,
/// записанный другим клиентом в старом формате, нельзя было бы слить.
fn prepare_for_save(db: &mut Database) -> AppResult<()> {
    match db.config.version {
        DatabaseVersion::KDB4(minor) if minor == crate::vault::target_minor() => Ok(()),
        DatabaseVersion::KDB4(_) => db
            .upgrade()
            .map_err(|e| AppError::new("save_failed", format!("Не удалось обновить формат базы: {e}"))),
        DatabaseVersion::KDB3(_) => {
            db.config.version = CURRENT_TARGET_DATABASE_VERSION;
            Ok(())
        }
        _ => Err(AppError::new("bad_format", "Этот формат нельзя сохранить как KDBX")),
    }
}

fn open_db(data: &[u8], key: &DatabaseKey) -> AppResult<Database> {
    let mut reader = data;
    Ok(Database::open(&mut reader, key.clone())?)
}

/// Расшифровывает новую ревизию тем же ключом. Если ключ не подошёл
/// (мастер-пароль меняли на другом устройстве), базу придётся заблокировать.
fn reopen(data: &[u8], key: Option<DatabaseKey>) -> (Option<OpenVault>, bool) {
    let Some(key) = key else {
        return (None, false);
    };
    match open_db(data, &key) {
        Ok(db) => (Some(OpenVault { db, key }), false),
        Err(_) => (None, true),
    }
}

fn report(log: &MergeLog) -> MergeReport {
    let mut report = MergeReport {
        warnings: log.warnings.clone(),
        ..MergeReport::default()
    };
    for event in &log.events {
        match (&event.target, &event.event_type) {
            (MergeEventTarget::Entry(_), MergeEventType::Created) => report.entries_created += 1,
            (MergeEventTarget::Entry(_), MergeEventType::Updated) => report.entries_updated += 1,
            (MergeEventTarget::Entry(_), MergeEventType::Deleted) => report.entries_deleted += 1,
            (MergeEventTarget::Entry(_), MergeEventType::LocationUpdated) => report.entries_moved += 1,
            (MergeEventTarget::Group(_), _) => report.groups_changed += 1,
            _ => report.other_changes += 1,
        }
    }
    report
}

fn sibling_path(path: &Path, label: &str, stamp: &str) -> AppResult<PathBuf> {
    let stem = path
        .file_stem()
        .ok_or_else(|| AppError::invalid("Некорректный путь к базе"))?
        .to_string_lossy()
        .to_string();
    let extension = path
        .extension()
        .map(|e| e.to_string_lossy().to_string())
        .unwrap_or_else(|| "kdbx".to_string());
    let dir = path.parent().unwrap_or_else(|| Path::new("."));

    let mut candidate = dir.join(format!("{stem} ({label} {stamp}).{extension}"));
    let mut counter = 2;
    while candidate.exists() {
        candidate = dir.join(format!("{stem} ({label} {stamp} {counter}).{extension}"));
        counter += 1;
    }
    Ok(candidate)
}

/// Резервная копия файла перед заменой.
fn backup_file(path: &Path, data: &[u8]) -> AppResult<PathBuf> {
    let stamp = Local::now().format("%d.%m.%Y %H-%M-%S").to_string();
    let backup = sibling_path(path, "backup", &stamp)?;
    write_atomic(&backup, data)?;
    Ok(backup)
}

/// Копия удалённой версии при конфликте.
fn conflict_copy_path(path: &Path) -> AppResult<PathBuf> {
    let stamp = Local::now().format("%d.%m.%Y %H-%M").to_string();
    sibling_path(path, "conflict", &stamp)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture() -> Vec<u8> {
        let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/keepassxc31.kdbx");
        fs::read(path).expect("эталонная база KeePassXC 3.1")
    }

    /// Локальная версия в формате KDBX 3.1, удалённая — та же база в 4.1:
    /// результат должен сохраняться и открываться как KDBX 4.1.
    #[test]
    fn merge_of_legacy_local_version_is_saved_as_kdbx41() {
        let key = DatabaseKey::new().with_password("test");
        let local = fixture();

        let mut remote_db = open_db(&local, &key).expect("удалённая версия");
        remote_db.config.version = CURRENT_TARGET_DATABASE_VERSION;
        let mut remote = Vec::new();
        remote_db.save(&mut remote, key.clone()).expect("сохранение 4.1");

        let merged = merge(&local, &remote, &key).expect("слияние");
        let mut reader = merged.data.as_slice();
        let reopened = Database::open(&mut reader, key).expect("результат открывается");
        assert_eq!(reopened.config.version, CURRENT_TARGET_DATABASE_VERSION);
        assert!(reopened.num_entries() >= 5, "записи локальной версии сохранены");
    }

    /// Две разные базы сливать нельзя: keepass паникует на разных корневых группах,
    /// поэтому движок отказывает заранее, без паники.
    #[test]
    fn merge_rejects_unrelated_databases() {
        let key = DatabaseKey::new().with_password("test");
        let local = fixture();
        let (_, remote) = crate::vault::create_database("Другая", "test").expect("новая база");

        let reason = merge(&local, &remote, &key).err().expect("причина");
        assert!(reason.contains("корневые группы"), "{reason}");
    }

    /// Локальная версия в формате KDBX 4.0 (так её записывает KeePassXC):
    /// перед сохранением формат обновляется до 4.1.
    #[test]
    fn merge_upgrades_local_kdbx40() {
        let key = DatabaseKey::new().with_password("test");
        let mut base = open_db(&fixture(), &key).expect("локальная версия");
        base.config.version = DatabaseVersion::KDB4(0);
        let other = open_db(&fixture(), &key).expect("удалённая версия");

        base.merge(&other).expect("слияние");
        prepare_for_save(&mut base).expect("обновление формата");
        assert_eq!(base.config.version, CURRENT_TARGET_DATABASE_VERSION);

        let mut data = Vec::new();
        base.save(&mut data, key.clone()).expect("сохранение результата");
        let mut reader = data.as_slice();
        let reopened = Database::open(&mut reader, key).expect("результат открывается");
        assert_eq!(reopened.config.version, CURRENT_TARGET_DATABASE_VERSION);
    }

    /// Разные мастер-пароли: слияние невозможно, возвращается понятная причина.
    #[test]
    fn merge_reports_different_passwords() {
        let key = DatabaseKey::new().with_password("test");
        let remote_key = DatabaseKey::new().with_password("two");
        let local = fixture();
        // Та же база, но сохранённая под другим мастер-паролем.
        let mut remote_db = open_db(&local, &key).expect("удалённая версия");
        remote_db.config.version = CURRENT_TARGET_DATABASE_VERSION;
        let mut remote = Vec::new();
        remote_db.save(&mut remote, remote_key.clone()).expect("сохранение");

        let reason = merge(&local, &remote, &key).err().expect("причина");
        assert!(reason.contains("мастер-пароли"), "{reason}");
        // Удалённая версия под своим ключом открывается — значит, дело не в файле.
        let mut reader = remote.as_slice();
        assert!(Database::open(&mut reader, remote_key).is_ok());
    }
}
