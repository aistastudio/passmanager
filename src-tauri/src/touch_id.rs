//! Быстрый доступ привязан к пути и корню KDBX. Ни пароль, ни биометрия
//! не входят в DTO, настройки, синхронизацию или файл базы.
use std::fs;
use std::io::{ErrorKind, Read};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use serde::Serialize;
use sha2::{Digest, Sha256};
use tauri::State;
use zeroize::Zeroizing;

use crate::AppState;
use crate::dto::VaultSnapshot;
use crate::error::{AppError, AppResult};
use crate::{fsutil, vault};

#[cfg(target_os = "macos")]
mod native;

#[cfg(test)]
mod tests;

pub(crate) trait Provider: Send + Sync {
    fn available(&self) -> AppResult<()>;
    fn prepare(&self, _english: bool) {}
    fn cancel(&self) {}
    fn seal(&self, binding: &[u8], password: &str) -> AppResult<Vec<u8>>;
    fn open(&self, binding: &[u8], blob: &[u8]) -> AppResult<Zeroizing<String>>;
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Status {
    supported: bool,
    available: bool,
    enabled: bool,
    reason: Option<String>,
    epoch: String,
}

const MAX_RECORD: usize = 1024 * 1024;
const DOMAIN: &[u8] = b"Passmanager.TouchID.v1\0";

fn unavailable() -> AppError {
    AppError::new("touch_id_unavailable", "Touch ID недоступен. Введите мастер-пароль.")
}

fn invalidated() -> AppError {
    AppError::new(
        "touch_id_invalidated",
        "Откройте базу мастер-паролем и настройте Touch ID заново.",
    )
}

fn cancelled() -> AppError {
    AppError::new("touch_id_cancelled", "Запрос Touch ID отменён.")
}

fn binding(id: &str, root: &[u8]) -> Vec<u8> {
    [DOMAIN, Sha256::digest(id.as_bytes()).as_slice(), root].concat()
}

fn root_hash(open: &vault::OpenVault) -> [u8; 32] {
    Sha256::digest(open.db.root().id().uuid().as_bytes()).into()
}

struct Active {
    id: String,
    cancelled: bool,
}

// Метка из status отсекает запрос, который IPC доставил после отмены.
// Не связана с ключами и не сохраняется между запусками приложения.
#[derive(Default)]
struct Requests {
    epoch: u64,
    current: Option<Active>,
}

pub(crate) struct TouchId {
    directory: PathBuf,
    provider: Arc<dyn Provider>,
    active: Mutex<Requests>,
}

// Только один системный диалог. При отмене не освобождаем место до
// возврата нативного вызова, иначе поздний ответ попадёт в другой запрос.
struct Attempt<'a>(&'a TouchId);

impl Drop for Attempt<'_> {
    fn drop(&mut self) {
        self.0.active.lock().unwrap_or_else(|e| e.into_inner()).current.take();
    }
}

impl Attempt<'_> {
    fn while_active<T>(&self, action: impl FnOnce() -> AppResult<T>) -> AppResult<T> {
        let active = self.0.active.lock().unwrap_or_else(|e| e.into_inner());
        if active.current.as_ref().is_some_and(|request| !request.cancelled) {
            action()
        } else {
            Err(cancelled())
        }
    }
}

impl TouchId {
    pub fn system(dir: Option<PathBuf>) -> Option<Self> {
        #[cfg(target_os = "macos")]
        return dir.map(|path| Self {
            directory: path.join("touch-id-v1"),
            provider: Arc::new(native::Native),
            active: Mutex::default(),
        });
        #[cfg(not(target_os = "macos"))]
        {
            let _ = dir;
            None
        }
    }

    fn epoch(&self) -> String {
        self.active.lock().unwrap_or_else(|e| e.into_inner()).epoch.to_string()
    }

    fn begin(&self, id: &str, epoch: &str, language: Option<&str>) -> AppResult<Attempt<'_>> {
        let mut active = self.active.lock().unwrap_or_else(|e| e.into_inner());
        if epoch != active.epoch.to_string() {
            return Err(cancelled());
        }
        if active.current.is_some() {
            return Err(AppError::new("busy", "Дождитесь завершения запроса Touch ID."));
        }
        self.provider.prepare(language == Some("en"));
        active.current = Some(Active {
            id: id.into(),
            cancelled: false,
        });
        Ok(Attempt(self))
    }

    fn cancel(&self, id: Option<&str>) {
        let mut active = self.active.lock().unwrap_or_else(|e| e.into_inner());
        active.epoch = active.epoch.wrapping_add(1);
        if let Some(request) = active
            .current
            .as_mut()
            .filter(|request| id.is_none_or(|id| request.id == id))
        {
            request.cancelled = true;
            self.provider.cancel();
        }
    }

    fn file(&self, id: &str) -> PathBuf {
        self.directory.join(crate::sync::sha256_hex(id.as_bytes()))
    }

    // Не разыменовываем перенаправленную папку, в том числе при удалении.
    // Битая ссылка на саму запись считается привязкой, которую можно удалить.
    fn entry(&self, id: &str) -> AppResult<Option<fs::FileType>> {
        match fs::symlink_metadata(&self.directory) {
            Ok(dir) if !dir.is_dir() => return Err(AppError::invalid("Папка Touch ID недоступна")),
            Err(error) if error.kind() == ErrorKind::NotFound => return Ok(None),
            Err(error) => return Err(error.into()),
            Ok(_) => {}
        }
        match fs::symlink_metadata(self.file(id)) {
            Ok(metadata) => Ok(Some(metadata.file_type())),
            Err(error) if error.kind() == ErrorKind::NotFound => Ok(None),
            Err(error) => Err(error.into()),
        }
    }

    fn read(&self, id: &str) -> AppResult<Vec<u8>> {
        if !self.entry(id)?.is_some_and(|kind| kind.is_file()) {
            return Err(invalidated());
        }
        let path = self.file(id);
        let mut record = Vec::new();
        fs::File::open(path)?
            .take(MAX_RECORD as u64 + 1)
            .read_to_end(&mut record)?;
        if record.len() <= 32 || record.len() > MAX_RECORD {
            return Err(invalidated());
        }
        Ok(record)
    }

    fn save(&self, id: &str, record: &[u8]) -> AppResult<()> {
        if record.len() <= 32 || record.len() > MAX_RECORD {
            return Err(invalidated());
        }
        let mut builder = fs::DirBuilder::new();
        #[cfg(unix)]
        {
            use std::os::unix::fs::DirBuilderExt;
            builder.mode(0o700);
        }
        builder.recursive(true).create(&self.directory)?;
        if !fs::symlink_metadata(&self.directory)?.is_dir() {
            return Err(AppError::invalid("Папка Touch ID недоступна"));
        }
        fsutil::write_new(&self.file(id), record)
    }
}

impl AppState {
    fn biometric(&self) -> AppResult<&TouchId> {
        self.touch_id.as_ref().ok_or_else(unavailable)
    }

    pub(crate) fn cancel_biometric(&self, id: Option<&str>) {
        if let Some(device) = &self.touch_id {
            device.cancel(id);
        }
    }

    // Вызывать под блокировкой реестра, чтобы ожидающая операция не
    // установила сеанс или привязку после удаления базы.
    pub(crate) fn forget_biometric(&self, id: &str) -> AppResult<()> {
        let Some(device) = &self.touch_id else {
            return Ok(());
        };
        device.cancel(Some(id));
        if device.entry(id)?.is_none() {
            return Ok(());
        }
        match fs::remove_file(device.file(id)) {
            Ok(()) => Ok(()),
            Err(error) if error.kind() == ErrorKind::NotFound => Ok(()),
            Err(error) => Err(error.into()),
        }
    }
}

#[tauri::command(async)]
pub(crate) fn touch_id_status(state: State<'_, AppState>, id: String) -> AppResult<Status> {
    state.registry().generation(&id)?;
    let Some(device) = &state.touch_id else {
        return Ok(Status {
            supported: false,
            available: false,
            enabled: false,
            reason: None,
            epoch: String::new(),
        });
    };
    let reason = device.provider.available().err().map(|error| error.message);
    Ok(Status {
        supported: true,
        epoch: device.epoch(),
        available: reason.is_none(),
        enabled: device.entry(&id)?.is_some(),
        reason,
    })
}

#[tauri::command(async)]
pub(crate) fn cancel_touch_id(state: State<'_, AppState>) {
    state.cancel_biometric(None);
}

#[tauri::command(async)]
pub(crate) fn disable_touch_id(state: State<'_, AppState>, id: String) -> AppResult<()> {
    let registry = state.registry();
    registry.generation(&id)?;
    state.forget_biometric(&id)
}

#[tauri::command]
pub(crate) async fn enable_touch_id(
    state: State<'_, AppState>,
    id: String,
    password: Option<String>,
    epoch: String,
    language: Option<String>,
) -> AppResult<()> {
    let password = password.map(Zeroizing::new);
    let device = state.biometric()?;
    let attempt = device.begin(&id, &epoch, language.as_deref())?;
    let (generation, path, source_hash, key) = {
        let registry = state.registry();
        attempt.while_active(|| Ok(()))?;
        let hash = match registry.source_hash(&id)? {
            Some(hash) => Some(hash.to_owned()),
            None => registry.draft_source_hash(&id)?,
        };
        let key = match password {
            Some(value) if value.is_empty() => {
                return Err(AppError::invalid("Введите мастер-пароль базы."));
            }
            Some(value) => vault::VaultKey::from_secret(value),
            None => registry.key_of(&id).ok_or_else(AppError::locked)?,
        };
        if device.entry(&id)?.is_some() {
            return Err(AppError::invalid("Сначала отключите прежнюю привязку Touch ID."));
        }
        (registry.generation(&id)?, registry.path_of(&id)?, hash, key)
    };

    // Проверяем файл до показа системного диалога. Для закрытой базы не
    // устанавливаем сеанс и не возвращаем данные в интерфейс.
    let verified = tauri::async_runtime::spawn_blocking(move || {
        let open = vault::open_file_with_key(&path, key)?;
        if source_hash.is_some_and(|expected| open.source_hash != expected) {
            return Err(AppError::new(
                "external_change",
                "Файл изменился. Откройте базу заново.",
            ));
        }
        Ok((root_hash(&open), open.key, path, open.source_hash))
    })
    .await
    .map_err(|_| unavailable())??;
    attempt.while_active(|| Ok(()))?;
    let provider = device.provider.clone();
    let (root, key, path, hash) = verified;
    let aad = binding(&id, &root);
    let record = tauri::async_runtime::spawn_blocking(move || {
        provider.available()?;
        let sealed = provider.seal(&aad, key.password())?;
        drop(key);
        fsutil::check_file(&path, &hash)?;
        Ok::<_, AppError>([root.as_slice(), sealed.as_slice()].concat())
    })
    .await
    .map_err(|_| unavailable())??;

    let registry = state.registry();
    registry.check_generation(&id, generation)?;
    attempt.while_active(|| device.save(&id, &record))
}

#[tauri::command]
pub(crate) async fn unlock_vault_touch_id(
    state: State<'_, AppState>,
    id: String,
    epoch: String,
    language: Option<String>,
) -> AppResult<VaultSnapshot> {
    let device = state.biometric()?;
    let attempt = device.begin(&id, &epoch, language.as_deref())?;
    let (generation, path, draft, record) = {
        let registry = state.registry();
        attempt.while_active(|| Ok(()))?;
        let (generation, path, draft) = registry.begin_unlock(&id)?;
        (generation, path, draft, device.read(&id)?)
    };
    let provider = device.provider.clone();
    let aad = binding(&id, &record[..32]);
    let (opened, record) = tauri::async_runtime::spawn_blocking(move || {
        provider.available()?;
        let password = provider.open(&aad, &record[32..])?;
        let result = match draft {
            Some(draft) => draft.decrypt(&password),
            None => vault::open_file(&path, &password).map(|open| (open, None, false)),
        };
        drop(password);
        let opened = result.map_err(|error| {
            if error.code == "wrong_password" {
                invalidated()
            } else {
                error
            }
        })?;
        if root_hash(&opened.0) != record[..32] {
            return Err(invalidated());
        }
        Ok((opened, record))
    })
    .await
    .map_err(|_| unavailable())??;

    let mut registry = state.registry();
    attempt.while_active(|| {
        if device.read(&id)? != record {
            return Err(invalidated());
        }
        registry.finish_unlock(&id, generation, opened)
    })
}
