//! Движок синхронизации одной базы.
//!
//! Логика не зависит от Tauri: на входе — клиент сервера, путь к файлу и
//! привязка, на выходе — что сделано и каким должно стать локальное состояние.

use std::fs;
use std::path::{Path, PathBuf};

use chrono::Local;
use keepass::db::Database;
use keepass::db::merge::{MergeEventTarget, MergeEventType, MergeLog};
use keepass::{CURRENT_TARGET_DATABASE_VERSION, DatabaseKey, DatabaseVersion};
use serde::{Deserialize, Serialize};

use crate::error::{AppError, AppResult};
use crate::fsutil::{replace_vault_checked, write_new};
use crate::sync::client::{IfMatch, PushOutcome, RemoteVault, SyncClient};
use crate::sync::sha256_hex;
use crate::sync::state::VaultSync;
use crate::vault::{OpenVault, VaultKey};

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
    /// Файл меняется только под блокировкой реестра после проверки сеанса.
    pub replacement: Option<(String, Vec<u8>)>,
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
    pub fn commit(&mut self, path: &Path) -> AppResult<()> {
        self.commit_with_retention(path, crate::backups::DEFAULT_RETENTION)
    }

    pub(crate) fn commit_with_retention(&mut self, path: &Path, retention: usize) -> AppResult<()> {
        if let Some((expected, data)) = self.replacement.take() {
            self.backup =
                replace_vault_checked(path, &data, &expected, retention).map_err(|error| {
                    if error.code == "external_change" {
                        AppError::new("external_change", "Файл изменился во время синхронизации")
                    } else {
                        error
                    }
                })?;
        }
        Ok(())
    }

    fn unchanged(action: SyncAction, link: &VaultSync) -> Self {
        Self {
            replacement: None,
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
    key: Option<VaultKey>,
    dirty: bool,
) -> AppResult<SyncOutcome> {
    sync_with_mode(client, path, link, key, dirty, false).await
}

/// Фоновая проверка может применить входящую версию только к чистому
/// файлу. Отправка локальных изменений и слияние требуют явной синхронизации.
pub async fn sync_incoming(
    client: &SyncClient,
    path: &Path,
    link: &VaultSync,
    key: Option<VaultKey>,
    dirty: bool,
) -> AppResult<SyncOutcome> {
    sync_with_mode(client, path, link, key, dirty, true).await
}

async fn sync_with_mode(
    client: &SyncClient,
    path: &Path,
    link: &VaultSync,
    key: Option<VaultKey>,
    dirty: bool,
    incoming_only: bool,
) -> AppResult<SyncOutcome> {
    if link.conflict_copy.is_some() {
        let mut pending = SyncOutcome::unchanged(SyncAction::KeptBoth, link);
        pending.conflict_copy = link.conflict_copy.as_ref().map(PathBuf::from);
        pending.warnings.push("Выберите версию в настройках облака".into());
        return Ok(pending);
    }
    if dirty {
        // Несохранённые изменения ещё не в файле: отправлять нечего, а заменять файл нельзя.
        return Ok(SyncOutcome::unchanged(SyncAction::Skipped, link));
    }

    let local = fs::read(path)?;
    let local_sha = sha256_hex(&local);
    if incoming_only && local_sha != link.synced_sha256 {
        let mut pending = SyncOutcome::unchanged(SyncAction::Skipped, link);
        pending
            .warnings
            .push("Локальный файл изменился. Запустите синхронизацию вручную.".into());
        return Ok(pending);
    }
    let remote = client.get_vault(&link.vault_id).await?;
    validate_remote_id(&link.vault_id, &remote)?;
    validate_revision(link, remote.revision, &remote.sha256)?;

    let local_changed = local_sha != link.synced_sha256;
    let remote_changed = remote.revision != link.base_revision;

    if !remote_changed {
        if !local_changed {
            return Ok(SyncOutcome::unchanged(SyncAction::UpToDate, link));
        }
        return push(client, path, link, key, local, local_sha, &remote).await;
    }

    if remote.sha256 == local_sha {
        return Ok(SyncOutcome {
            action: SyncAction::UpToDate,
            base_revision: remote.revision,
            synced_sha256: local_sha,
            ..SyncOutcome::unchanged(SyncAction::UpToDate, link)
        });
    }
    if !local_changed {
        return pull(client, local_sha, key, &remote, incoming_only).await;
    }

    resolve_conflict(client, path, link, key, local, local_sha, &remote).await
}

/// Подключает локальный файл к уже существующей базе в облаке: скачивает
/// текущую ревизию и заменяет ею локальный файл (с резервной копией).
pub async fn adopt(client: &SyncClient, path: &Path, remote_id: &str, key: Option<VaultKey>) -> AppResult<SyncOutcome> {
    let expected = sha256_hex(&fs::read(path)?);
    let remote = client.get_vault(remote_id).await?;
    validate_remote_id(remote_id, &remote)?;
    pull(client, expected, key, &remote, false).await
}

/// Выбор относится только к показанной пользователю ревизии.
/// Если версия уже другая, сохраняем новую копию и снова запрашиваем выбор.
pub async fn resolve_choice(
    client: &SyncClient,
    path: &Path,
    link: &VaultSync,
    key: Option<VaultKey>,
    use_remote: bool,
) -> AppResult<SyncOutcome> {
    let local = fs::read(path)?;
    let hash = sha256_hex(&local);
    resolve_choice_checked(client, path, link, key, use_remote, local, || {
        crate::fsutil::check_file(path, &hash)
    })
    .await
}

/// `local` — именно те байты, которые видел пользователь. Проверка повторяется
/// после сетевых запросов, перед публикацией либо подготовкой замены файла.
pub(crate) async fn resolve_choice_checked(
    client: &SyncClient,
    path: &Path,
    link: &VaultSync,
    key: Option<VaultKey>,
    use_remote: bool,
    local: Vec<u8>,
    validate: impl Fn() -> AppResult<()>,
) -> AppResult<SyncOutcome> {
    if link.conflict_copy.is_none() {
        return Err(AppError::invalid("Нет конфликта"));
    }
    let local_sha = sha256_hex(&local);
    let remote = client.get_vault(&link.vault_id).await?;
    validate_remote_id(&link.vault_id, &remote)?;
    validate_revision(link, remote.revision, &remote.sha256)?;
    validate()?;
    if remote.revision == link.base_revision && !use_remote {
        check_kdbx(&local)?;
        if let Some(key) = &key
            && open_db(&local, &key.database_key()).is_err()
        {
            return Err(AppError::new(
                "sync_integrity",
                "Не удалось открыть локальную версию текущим ключом",
            ));
        }
        validate()?;
        if let PushOutcome::Created(vault) = client
            .upload(&link.vault_id, local, IfMatch::Revision(link.base_revision))
            .await?
        {
            validate_publication(link, &vault, link.base_revision, &local_sha)?;
            return Ok(SyncOutcome {
                base_revision: vault.revision,
                synced_sha256: local_sha,
                ..SyncOutcome::unchanged(SyncAction::Pushed, link)
            });
        }
    }

    let (revision, bytes, _) = download_latest(client, link, remote.revision, &remote.sha256).await?;
    validate()?;
    if revision == link.base_revision {
        if !use_remote {
            return Err(AppError::new(
                "sync_integrity",
                "Сервер отклонил публикацию текущей ревизии",
            ));
        }
        check_kdbx(&bytes)?;
        let (reopened, reload_failed) = reopen_conflict(&bytes, key)?;
        return Ok(SyncOutcome {
            replacement: Some((local_sha, bytes)),
            reopened,
            reload_failed,
            ..SyncOutcome::unchanged(SyncAction::Pulled, link)
        });
    }
    keep_both(
        path,
        &bytes,
        revision,
        "Облачная версия изменилась. Сравните новую копию и выберите версию ещё раз.",
    )
}

/// При наличии ключа отличаем явно повреждённое зашифрованное содержимое
/// от версии с другим мастер-паролем. В KDBX3 ошибка дешифровки неоднозначна.
pub(crate) fn reopen_conflict(data: &[u8], key: Option<VaultKey>) -> AppResult<(Option<OpenVault>, bool)> {
    use keepass::{db::DatabaseOpenError, error::DatabaseKeyError};
    let Some(key) = key else {
        return Ok((None, false));
    };
    match Database::parse(data, key.database_key()) {
        Ok(db) => Ok((
            Some(OpenVault {
                db,
                key,
                source_hash: sha256_hex(data),
            }),
            false,
        )),
        Err(DatabaseOpenError::Key(DatabaseKeyError::IncorrectKey)) => Ok((None, true)),
        Err(DatabaseOpenError::Cryptography(_))
            if matches!(Database::get_version(&mut &data[..]), Ok(DatabaseVersion::KDB3(_))) =>
        {
            Ok((None, true))
        }
        Err(_) => Err(AppError::new(
            "sync_integrity",
            "Не удалось прочитать содержимое облачной базы",
        )),
    }
}

fn validate_revision(link: &VaultSync, revision: i64, hash: &str) -> AppResult<()> {
    if revision < link.base_revision || (revision == link.base_revision && hash != link.synced_sha256) {
        return Err(AppError::new(
            "sync_integrity",
            "Облачная ревизия не совпала с сохранённой версией",
        ));
    }
    Ok(())
}

fn validate_remote_id(expected: &str, remote: &RemoteVault) -> AppResult<()> {
    if remote.id != expected {
        return Err(AppError::new("sync_integrity", "Сервер вернул другую базу"));
    }
    Ok(())
}

fn validate_publication(link: &VaultSync, remote: &RemoteVault, previous: i64, hash: &str) -> AppResult<()> {
    validate_remote_id(&link.vault_id, remote)?;
    if remote.revision <= previous || remote.sha256 != hash {
        return Err(AppError::new(
            "sync_integrity",
            "Сервер подтвердил другую ревизию или содержимое",
        ));
    }
    Ok(())
}

async fn download_latest(
    client: &SyncClient,
    link: &VaultSync,
    observed_revision: i64,
    observed_hash: &str,
) -> AppResult<(i64, Vec<u8>, String)> {
    let (revision, bytes) = client.download(&link.vault_id, None).await?;
    let hash = sha256_hex(&bytes);
    validate_revision(link, revision, &hash)?;
    if revision < observed_revision || (revision == observed_revision && hash != observed_hash) {
        return Err(AppError::new(
            "sync_integrity",
            "Скачанная ревизия не совпала с метаданными сервера",
        ));
    }
    Ok((revision, bytes, hash))
}

/// Проверка доступной без ключа структуры: заголовок, контрольная сумма KDBX4
/// и полнота блоков. Подлинность зашифрованного содержимого проверяется при открытии.
pub(crate) fn check_kdbx(data: &[u8]) -> AppResult<()> {
    use keepass::{db::DatabaseOpenError, error::DatabaseKeyError};
    let mut reader = data;
    let version = Database::get_version(&mut reader).ok();
    if matches!(version, Some(DatabaseVersion::KDB3(_) | DatabaseVersion::KDB4(_)))
        && complete_kdbx_structure(reader, matches!(version, Some(DatabaseVersion::KDB4(_)))).is_some()
        // Пустой ключ позволяет штатному парсеру проверить внешний заголовок
        // (в KDBX4 также его SHA-256), не запуская KDF и не расшифровывая записи.
        && matches!(Database::parse(data, DatabaseKey::new()), Err(DatabaseOpenError::Key(DatabaseKeyError::EmptyKey)))
    {
        return Ok(());
    }
    Err(AppError::new(
        "sync_integrity",
        "Копия не является полным поддерживаемым файлом KDBX",
    ))
}

// keepass не предоставляет публичного API для проверки границ блоков без
// ключа. Проверяем длины перед вызовом парсера заголовка, чтобы обрезанное
// поле длиной меньше числа байт для u32/u64 не вызвало панику в нём.
fn complete_kdbx_structure(mut rest: &[u8], kdbx4: bool) -> Option<()> {
    use keepass::config::OuterCipherConfig;
    let mut outer_cipher = None;
    loop {
        let (&kind, tail) = rest.split_first()?;
        let (size, tail) = if kdbx4 {
            length_u32(tail)?
        } else {
            (
                u16::from_le_bytes(tail.get(..2)?.try_into().ok()?) as usize,
                tail.get(2..)?,
            )
        };
        let value = tail.get(..size)?;
        rest = tail.get(size..)?;
        match (kdbx4, kind) {
            (_, 0) => break,
            (false, 2) => outer_cipher = Some(OuterCipherConfig::try_from(value).ok()?),
            (_, 3) | (false, 10) if size != 4 => return None,
            (false, 6) if size != 8 => return None,
            (true, 11 | 12) => check_variant_lengths(value)?,
            _ => (),
        }
    }
    if !kdbx4 {
        // KDBX3: зашифрованы стартовые 32 байта и как минимум один заголовок блока.
        let complete_block = match outer_cipher? {
            OuterCipherConfig::AES256 | OuterCipherConfig::Twofish => rest.len() % 16 == 0,
            OuterCipherConfig::ChaCha20 => true,
            _ => false,
        };
        return (rest.len() > 72 && complete_block).then_some(());
    }
    rest = rest.get(64..)?; // SHA-256 и HMAC внешнего заголовка
    let mut has_payload = false;
    loop {
        let (size, tail) = length_u32(rest.get(32..)?)?; // HMAC блока, затем его длина
        rest = tail.get(size..)?;
        if size == 0 {
            return (has_payload && rest.is_empty()).then_some(());
        }
        has_payload = true;
    }
}

fn length_u32(bytes: &[u8]) -> Option<(usize, &[u8])> {
    let size = u32::from_le_bytes(bytes.get(..4)?.try_into().ok()?) as usize;
    Some((size, bytes.get(4..)?))
}

fn check_variant_lengths(mut bytes: &[u8]) -> Option<()> {
    bytes = bytes.get(2..)?; // версия VariantDictionary
    loop {
        let (&kind, tail) = bytes.split_first()?;
        if kind == 0 {
            return tail.is_empty().then_some(());
        }
        let (key_size, tail) = length_u32(tail)?;
        let (value_size, tail) = length_u32(tail.get(key_size..)?)?;
        if matches!(kind, 0x04 | 0x0c) && value_size != 4 || matches!(kind, 0x05 | 0x0d) && value_size != 8 {
            return None;
        }
        bytes = tail.get(value_size..)?;
    }
}

/// Восстанавливаем конкретную сохранённую ревизию, создавая отдельный файл.
/// Даже повреждённую копию не перезаписываем: в ней могли быть правки пользователя.
pub(crate) async fn recover_conflict(client: &SyncClient, path: &Path, link: &VaultSync) -> AppResult<PathBuf> {
    let (revision, data) = client.download(&link.vault_id, Some(link.base_revision)).await?;
    if revision != link.base_revision || sha256_hex(&data) != link.synced_sha256 {
        return Err(AppError::new(
            "sync_integrity",
            "Не удалось восстановить сохранённую облачную ревизию",
        ));
    }
    let copy = conflict_copy_path(path)?;
    write_new(&copy, &data)?;
    Ok(copy)
}

async fn push(
    client: &SyncClient,
    path: &Path,
    link: &VaultSync,
    key: Option<VaultKey>,
    local: Vec<u8>,
    local_sha: String,
    remote: &RemoteVault,
) -> AppResult<SyncOutcome> {
    check_kdbx(&local)?;
    match client
        .upload(&link.vault_id, local.clone(), IfMatch::Revision(link.base_revision))
        .await?
    {
        PushOutcome::Created(vault) => {
            validate_publication(link, &vault, link.base_revision, &local_sha)?;
            Ok(SyncOutcome {
                action: SyncAction::Pushed,
                base_revision: vault.revision,
                synced_sha256: local_sha,
                ..SyncOutcome::unchanged(SyncAction::Pushed, link)
            })
        }
        PushOutcome::Conflict { .. } => resolve_conflict(client, path, link, key, local, local_sha, remote).await,
    }
}

async fn pull(
    client: &SyncClient,
    expected: String,
    key: Option<VaultKey>,
    remote: &RemoteVault,
    incoming_only: bool,
) -> AppResult<SyncOutcome> {
    let (revision, data) = client.download(&remote.id, Some(remote.revision)).await?;
    let hash = sha256_hex(&data);
    if hash != remote.sha256 || revision != remote.revision {
        return Err(AppError::new(
            "sync_integrity",
            "Скачанная ревизия не совпала с метаданными сервера",
        ));
    }

    check_kdbx(&data)?;
    let (reopened, reload_failed) = reopen_conflict(&data, key)?;
    if incoming_only && reload_failed {
        return Err(AppError::new(
            "sync_integrity",
            "Не удалось открыть новую ревизию прежним ключом. Проверьте файл в облаке.",
        ));
    }
    Ok(SyncOutcome {
        action: SyncAction::Pulled,
        base_revision: revision,
        synced_sha256: hash,
        reopened,
        reload_failed,
        merge: None,
        conflict_copy: None,
        backup: None,
        replacement: Some((expected, data)),
        warnings: Vec::new(),
    })
}

/// Разрешает конфликт: файл изменён и локально, и на сервере.
///
/// Публикуем только готовый результат слияния одним условным запросом.
/// Исходная локальная версия остаётся в резервной копии на устройстве.
async fn resolve_conflict(
    client: &SyncClient,
    path: &Path,
    link: &VaultSync,
    key: Option<VaultKey>,
    local: Vec<u8>,
    local_sha: String,
    remote: &RemoteVault,
) -> AppResult<SyncOutcome> {
    let mut observed_revision = remote.revision;
    let mut observed_hash = remote.sha256.clone();
    for _ in 0..MERGE_ATTEMPTS {
        let (remote_revision, remote_data, remote_sha) =
            download_latest(client, link, observed_revision, &observed_hash).await?;
        if remote_sha == local_sha {
            return Ok(SyncOutcome {
                action: SyncAction::UpToDate,
                base_revision: remote_revision,
                synced_sha256: local_sha,
                ..SyncOutcome::unchanged(SyncAction::UpToDate, link)
            });
        }

        let Some(key) = key.clone() else {
            return keep_both(
                path,
                &remote_data,
                remote_revision,
                "База заблокирована: для слияния её нужно открыть",
            );
        };

        let merged = match merge(&local, &remote_data, &key.database_key()) {
            Ok(merged) => merged,
            Err(reason) => return keep_both(path, &remote_data, remote_revision, &reason),
        };
        let Merged {
            data: merged_data,
            sha: merged_sha,
            db: merged_db,
            log,
        } = merged;

        match client
            .upload(&link.vault_id, merged_data.clone(), IfMatch::Revision(remote_revision))
            .await?
        {
            PushOutcome::Conflict { .. } => {
                observed_revision = remote_revision;
                observed_hash = remote_sha;
            }
            PushOutcome::Created(vault) => {
                validate_publication(link, &vault, remote_revision, &merged_sha)?;
                return Ok(SyncOutcome {
                    action: SyncAction::Merged,
                    base_revision: vault.revision,
                    synced_sha256: merged_sha.clone(),
                    reopened: Some(OpenVault {
                        db: merged_db,
                        key,
                        source_hash: merged_sha,
                    }),
                    reload_failed: false,
                    merge: Some(report(&log)),
                    conflict_copy: None,
                    backup: None,
                    replacement: Some((local_sha, merged_data)),
                    warnings: log.warnings.clone(),
                });
            }
        }
    }

    let (remote_revision, remote_data, _) = download_latest(client, link, observed_revision, &observed_hash).await?;
    keep_both(
        path,
        &remote_data,
        remote_revision,
        "Слишком много одновременных изменений",
    )
}

/// Запасной путь: локальная версия остаётся основной, удалённая сохраняется рядом.
/// До явного выбора пользователя обе версии остаются независимыми.
fn keep_both(path: &Path, remote_data: &[u8], base_revision: i64, reason: &str) -> AppResult<SyncOutcome> {
    let copy = conflict_copy_path(path)?;
    write_new(&copy, remote_data)?;

    Ok(SyncOutcome {
        replacement: None,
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
    let mut base = open_db(local, key).map_err(|_| "Не удалось расшифровать локальную версию".to_string())?;
    let other = open_db(remote, key)
        .map_err(|_| "У версий разные мастер-пароли: автоматическое слияние невозможно".to_string())?;

    // Слияние в keepass паникует, если корневые группы не совпадают, а в релизной
    // сборке паника обрывает процесс. Проверяем заранее: это две версии одной базы или нет.
    if base.root().id().uuid() != other.root().id().uuid() {
        return Err(
            "У версий разные корневые группы: это не две версии одной базы, автоматическое слияние невозможно"
                .to_string(),
        );
    }

    let log = base
        .merge(&other)
        .map_err(|_| "Не удалось выполнить слияние".to_string())?;

    prepare_for_save(&mut base).map_err(|_| "Не удалось подготовить результат слияния к сохранению".to_string())?;
    let data = crate::vault::serialize_verified(&base, key.clone()).map_err(|error| error.message)?;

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
pub(crate) fn prepare_for_save(db: &mut Database) -> AppResult<()> {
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

    #[test]
    fn conflict_format_check_rejects_truncated_headers_and_payloads() {
        let (_, modern) = crate::vault::create_database("Тест", "fixture").unwrap();
        for bytes in [fixture(), modern.clone()] {
            check_kdbx(&bytes).unwrap();
            assert!(check_kdbx(&bytes[..12]).is_err());
            assert!(check_kdbx(&bytes[..bytes.len() - 1]).is_err());
        }
    }

    #[test]
    fn conflict_open_distinguishes_new_key_from_authenticated_corruption() {
        let (_, modern) = crate::vault::create_database("Тест", "fixture").unwrap();
        assert!(reopen_conflict(&modern, Some(VaultKey::new("wrong"))).unwrap().1);
        let mut tampered = modern;
        let last_hmac = tampered.len() - 36;
        tampered[last_hmac] ^= 1;
        check_kdbx(&tampered).unwrap();
        assert!(reopen_conflict(&tampered, Some(VaultKey::new("fixture"))).is_err());
    }

    #[tokio::test]
    async fn conflict_download_matching_local_bytes_cannot_rewind_the_revision() {
        use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
        use tokio::net::TcpListener;

        let local = fixture();
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("vault.kdbx");
        fs::write(&path, &local).unwrap();
        let link = VaultSync {
            vault_id: "vault-id".into(),
            base_revision: 3,
            synced_sha256: sha256_hex(b"saved base"),
            ..VaultSync::default()
        };
        let remote = RemoteVault {
            id: link.vault_id.clone(),
            name: String::new(),
            revision: 4,
            size: local.len() as i64,
            sha256: sha256_hex(b"latest"),
            created_at: chrono::Utc::now(),
            updated_at: chrono::Utc::now(),
        };
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let client = SyncClient::new(
            &format!("http://{}", listener.local_addr().unwrap()),
            Some("test-token".into()),
        )
        .unwrap();
        let stale_headers = format!("x-revision: 2\r\nx-content-sha256: {}\r\n", sha256_hex(&local));
        let responses = [
            (
                "POST /v1/auth/refresh ",
                String::new(),
                br#"{"accessToken":"fixture"}"#.to_vec(),
            ),
            (
                "GET /v1/vaults/vault-id ",
                String::new(),
                serde_json::to_vec(&remote).unwrap(),
            ),
            ("GET /v1/vaults/vault-id/blob ", stale_headers, local.clone()),
        ];
        let server = tokio::spawn(async move {
            for (method, headers, body) in responses {
                let (mut stream, _) = listener.accept().await.unwrap();
                let mut reader = BufReader::new(&mut stream);
                let mut line = String::new();
                reader.read_line(&mut line).await.unwrap();
                assert!(line.starts_with(method), "{line}");
                while !line.trim().is_empty() {
                    line.clear();
                    reader.read_line(&mut line).await.unwrap();
                }
                let header = format!(
                    "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n{headers}\r\n",
                    body.len()
                );
                stream.write_all(header.as_bytes()).await.unwrap();
                stream.write_all(&body).await.unwrap();
            }
        });

        let outcome = sync(&client, &path, &link, None, false).await;
        tokio::time::timeout(std::time::Duration::from_secs(2), server)
            .await
            .unwrap()
            .unwrap();
        let Err(error) = outcome else {
            panic!("accepted a stale conflict download")
        };
        assert_eq!(error.code, "sync_integrity");
        assert_eq!(fs::read(path).unwrap(), local);
        assert_eq!(dir.path().read_dir().unwrap().count(), 1);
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
