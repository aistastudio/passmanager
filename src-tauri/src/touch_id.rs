//! Быстрый доступ привязан к пути и корню KDBX. Ни пароль, ни биометрия
//! не входят в DTO, настройки, синхронизацию или файл базы.
use std::fs;
use std::io::{ErrorKind, Read};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use serde::Serialize;
use sha2::{Digest, Sha256};
use tauri::State;
use zeroize::Zeroizing;

use crate::AppState;
use crate::dto::VaultSnapshot;
use crate::error::{AppError, AppResult};
use crate::{fsutil, vault};

#[cfg(target_os = "windows")]
mod hello;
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
    fn forget(&self, _binding: &[u8], _blob: &[u8]) {}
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
#[cfg(not(target_os = "windows"))]
const DOMAIN: &[u8] = b"Passmanager.TouchID.v1\0";
#[cfg(target_os = "windows")]
const DOMAIN: &[u8] = b"Passmanager.WindowsHello.v1\0";

const METHOD: &str = if cfg!(target_os = "windows") {
    "Windows Hello"
} else {
    "Touch ID"
};

fn unavailable() -> AppError {
    AppError::new(
        "touch_id_unavailable",
        format!("{METHOD} недоступен. Введите мастер-пароль."),
    )
}

fn invalidated() -> AppError {
    AppError::new(
        "touch_id_invalidated",
        format!("Откройте базу мастер-паролем и настройте {METHOD} заново."),
    )
}

fn cancelled() -> AppError {
    AppError::new("touch_id_cancelled", format!("Запрос {METHOD} отменён."))
}

fn key_file_required() -> AppError {
    AppError::new(
        "touch_id_key_file",
        format!("{METHOD} недоступен для базы с ключевым файлом."),
    )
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

// Revoke a new OS key if enrollment is cancelled or the encrypted record cannot be saved.
struct Enrollment {
    provider: Arc<dyn Provider>,
    binding: Vec<u8>,
    record: Vec<u8>,
    saved: bool,
}

impl Drop for Enrollment {
    fn drop(&mut self) {
        if !self.saved {
            self.provider.forget(&self.binding, &self.record[32..]);
        }
    }
}

impl TouchId {
    pub fn system(dir: Option<PathBuf>, _window: Option<usize>) -> Option<Self> {
        #[cfg(target_os = "macos")]
        return dir.map(|path| Self {
            directory: path.join("touch-id-v1"),
            provider: Arc::new(native::Native),
            active: Mutex::default(),
        });
        #[cfg(target_os = "windows")]
        return dir.zip(_window).map(|(path, window)| Self {
            directory: path.join("windows-hello-v1"),
            provider: Arc::new(hello::Hello::new(window)),
            active: Mutex::default(),
        });
        #[cfg(not(any(target_os = "macos", target_os = "windows")))]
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
            return Err(AppError::new(
                "busy",
                format!("Дождитесь завершения запроса {METHOD}."),
            ));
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
            Ok(dir) if !dir.is_dir() => {
                return Err(AppError::invalid(format!("Папка {METHOD} недоступна")));
            }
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
            return Err(AppError::invalid(format!("Папка {METHOD} недоступна")));
        }
        fsutil::write_new(&self.file(id), record)
    }
}

impl AppState {
    fn biometric(&self) -> AppResult<&TouchId> {
        self.touch_id.as_ref().ok_or_else(unavailable)
    }

    pub(crate) fn biometric_directory(&self) -> Option<&Path> {
        self.touch_id.as_ref().map(|device| device.directory.as_path())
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
        if let Ok(record) = device.read(id) {
            device
                .provider
                .forget(&binding(id, &record[..32]), &record[32..]);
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
    let uses_key_file = state.registry().uses_key_file(&id)?;
    let Some(device) = &state.touch_id else {
        return Ok(Status {
            supported: false,
            available: false,
            enabled: false,
            reason: None,
            epoch: String::new(),
        });
    };
    let reason = if uses_key_file == Some(true) {
        Some(key_file_required().message)
    } else {
        device.provider.available().err().map(|error| error.message)
    };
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
    let session = state.os_session.active_epoch()?;
    let password = password.map(Zeroizing::new);
    let device = state.biometric()?;
    let attempt = device.begin(&id, &epoch, language.as_deref())?;
    let (generation, path, source_hash, key) = {
        let registry = state.registry();
        attempt.while_active(|| Ok(()))?;
        if registry.uses_key_file(&id)? == Some(true) {
            return Err(key_file_required());
        }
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
            return Err(AppError::invalid(format!(
                "Сначала отключите прежнюю привязку {METHOD}."
            )));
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
    state.os_session.check(session)?;
    attempt.while_active(|| Ok(()))?;
    let provider = device.provider.clone();
    let (root, key, path, hash) = verified;
    let aad = binding(&id, &root);
    let mut enrollment = tauri::async_runtime::spawn_blocking(move || {
        let password = key.password_for_biometric().ok_or_else(key_file_required)?;
        if password.is_empty() {
            return Err(AppError::invalid("Введите мастер-пароль базы."));
        }
        provider.available()?;
        let sealed = provider.seal(&aad, password)?;
        drop(key);
        let enrollment = Enrollment {
            provider,
            binding: aad,
            record: [root.as_slice(), sealed.as_slice()].concat(),
            saved: false,
        };
        fsutil::check_file(&path, &hash)?;
        Ok::<_, AppError>(enrollment)
    })
    .await
    .map_err(|_| unavailable())??;

    let registry = state.registry();
    state.os_session.check(session)?;
    registry.check_generation(&id, generation)?;
    attempt.while_active(|| {
        device.save(&id, &enrollment.record)?;
        enrollment.saved = true;
        Ok(())
    })
}

#[tauri::command]
pub(crate) async fn unlock_vault_touch_id(
    state: State<'_, AppState>,
    id: String,
    epoch: String,
    language: Option<String>,
) -> AppResult<VaultSnapshot> {
    let session = state.os_session.active_epoch()?;
    let device = state.biometric()?;
    let attempt = device.begin(&id, &epoch, language.as_deref())?;
    let (generation, path, draft, record) = {
        let registry = state.registry();
        attempt.while_active(|| Ok(()))?;
        if registry.uses_key_file(&id)? == Some(true) {
            return Err(key_file_required());
        }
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
    state.os_session.check(session)?;
    attempt.while_active(|| {
        if device.read(&id)? != record {
            return Err(invalidated());
        }
        registry.finish_unlock(&id, generation, opened)
    })
}
