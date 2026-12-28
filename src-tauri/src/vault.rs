use crate::sync::sha256_hex;
use std::collections::{HashMap, HashSet};
use std::fs::{self, File};
use std::path::{Path, PathBuf};

use base64::{Engine as _, engine::general_purpose::STANDARD};
use chrono::{DateTime, Datelike, Duration, NaiveDateTime};
use keepass::config::{CompressionConfig, DatabaseConfig, InnerCipherConfig, KdfConfig, OuterCipherConfig};
use keepass::db::{
    CustomDataItem, CustomDataValue, Database, Entry, EntryId, EntryMut, EntryRef, GroupId, GroupRef, TOTP, Times,
    Value, fields,
};
use keepass::{CURRENT_TARGET_DATABASE_VERSION, DatabaseKey, DatabaseVersion};
use uuid::Uuid;
use zeroize::Zeroizing;

use crate::dto::{
    AttachmentInfo, CopyField, CustomField, EntryDetail, EntryInput, EntrySummary, ExpiryFilter, GroupDto, HistoryItem,
    SearchAccess, SearchFilters, SearchHit, TotpCode, VaultInfo, VaultSnapshot,
};
use crate::error::{AppError, AppResult};
pub use crate::recovery::Draft;
use crate::recovery::{MAX_EDITOR_BYTES, RecoveryStore};

#[path = "vault_browser.rs"]
pub(crate) mod browser_access;
#[path = "vault_admin.rs"]
pub(crate) mod admin;
#[path = "vault_key.rs"]
pub(crate) mod key;
#[path = "bulk.rs"]
pub(crate) mod bulk;
pub use key::VaultKey;
#[path = "vault_report.rs"]
mod report;

const LEGACY_TOTP_SEED: &str = "TOTP Seed";
const LEGACY_TOTP_SETTINGS: &str = "TOTP Settings";
/// Поле для мнемонической фразы криптокошелька: всегда защищено и не участвует в поиске.
pub const SEED_PHRASE_FIELD: &str = "Seed phrase";

/// Ключ пользовательских данных записи, в котором хранится её тип.
/// В чужих клиентах это не показывается среди полей записи.
const KIND_CUSTOM_DATA_KEY: &str = "Passmanager.Type";
const FAVORITE_CUSTOM_DATA_KEY: &str = "Passmanager.Favorite";
const URL_ALIASES_CUSTOM_DATA_KEY: &str = "Passmanager.UrlAliases";

fn entry_url_aliases_data(entry: &Entry) -> Option<&str> {
    match entry.custom_data.get(URL_ALIASES_CUSTOM_DATA_KEY)?.value.as_ref()? {
        CustomDataValue::String(raw) => Some(raw),
        _ => None,
    }
}

fn entry_url_aliases(entry: &Entry) -> Vec<String> {
    entry_url_aliases_data(entry)
        .and_then(|raw| serde_json::from_str(raw).ok())
        .unwrap_or_default()
}

fn https_alias_origin(url: &str) -> Option<String> {
    if url.contains('*') || url.chars().any(|c| c.is_ascii_control()) {
        return None;
    }
    browser_access::https_origin(url).filter(|origin| !origin.contains('*'))
}

fn entry_favorite(entry: &Entry) -> bool {
    match entry
        .custom_data
        .get(FAVORITE_CUSTOM_DATA_KEY)
        .and_then(|item| item.value.as_ref())
    {
        Some(CustomDataValue::String(value)) => value.eq_ignore_ascii_case("true"),
        // keepass интерпретирует строки CustomData, допустимые в Base64, как двоичные данные.
        Some(CustomDataValue::Binary(value)) => STANDARD.encode(value).eq_ignore_ascii_case("true"),
        _ => false,
    }
}

fn set_entry_favorite(entry: &mut Entry, favorite: bool, modified: NaiveDateTime) {
    entry.custom_data.insert(
        FAVORITE_CUSTOM_DATA_KEY.into(),
        CustomDataItem {
            value: Some(CustomDataValue::String(favorite.to_string())),
            last_modification_time: Some(modified),
        },
    );
}

/// Поля типизированных записей, которые всегда сохраняются защищёнными.
const PROTECTED_CUSTOM_FIELDS: [&str; 4] = [SEED_PHRASE_FIELD, "Card number", "CVV", "PIN"];

fn is_protected_custom_field(key: &str) -> bool {
    PROTECTED_CUSTOM_FIELDS.contains(&key)
        || key
            .to_ascii_lowercase()
            .strip_prefix("passmanager.access.")
            .and_then(|field| field.split_once('.'))
            .is_some_and(|(_, name)| matches!(name, "password" | "privatekey" | "passphrase" | "totp"))
}

fn is_access_totp_key(key: &str) -> bool {
    key.to_ascii_lowercase()
        .strip_prefix("passmanager.access.")
        .and_then(|field| field.split_once('.'))
        .is_some_and(|(_, name)| name == "totp")
}

/// Тип записи из её пользовательских данных.
fn entry_kind(entry: &Entry) -> Option<String> {
    match entry
        .custom_data
        .get(KIND_CUSTOM_DATA_KEY)
        .and_then(|item| item.value.as_ref())
    {
        Some(CustomDataValue::String(kind)) if !kind.is_empty() => Some(kind.clone()),
        _ => None,
    }
}

/// Поля, по которым запись узнаётся как карта, адрес или криптокошелёк.
const CARD_FIELDS: [&str; 6] = ["Card number", "Expiry", "CVV", "Cardholder", "PIN", "Bank"];
const ADDRESS_FIELDS: [&str; 8] = [
    "Full name",
    "Address line 1",
    "Address line 2",
    "City",
    "State/Region",
    "Postal code",
    "Country",
    "Phone",
];
const CRYPTO_FIELDS: [&str; 3] = [SEED_PHRASE_FIELD, "Wallet address", "Derivation path"];

/// Тип записи, если он не сохранён явно: угадывается по заполненным полям.
fn infer_kind(entry: &Entry) -> &'static str {
    let has = |keys: &[&str]| keys.iter().any(|key| entry.fields.contains_key(*key));
    let filled = |key: &str| entry.get(key).is_some_and(|value| !value.is_empty());

    if entry.fields.contains_key("Passmanager.DeviceType")
        || entry
            .fields
            .keys()
            .any(|key| access_field_id(key).is_some() || is_extra_address(key))
    {
        "server"
    } else if has(&CARD_FIELDS) {
        "card"
    } else if has(&ADDRESS_FIELDS) {
        "address"
    } else if has(&CRYPTO_FIELDS) {
        "crypto"
    } else if filled(fields::USERNAME) || filled(fields::PASSWORD) || filled(fields::URL) || filled(fields::OTP) {
        "login"
    } else {
        "note"
    }
}

fn resolved_kind(entry: &Entry) -> String {
    entry_kind(entry).unwrap_or_else(|| infer_kind(entry).to_string())
}

fn set_entry_kind(entry: &mut Entry, kind: Option<&str>) {
    match kind.map(str::trim).filter(|kind| !kind.is_empty()) {
        Some(kind) => {
            entry.custom_data.insert(
                KIND_CUSTOM_DATA_KEY.to_string(),
                CustomDataItem {
                    value: Some(CustomDataValue::String(kind.to_string())),
                    last_modification_time: Some(Times::now()),
                },
            );
        }
        None => {
            entry.custom_data.remove(KIND_CUSTOM_DATA_KEY);
        }
    }
}
const RECYCLE_BIN_NAME: &str = "Recycle Bin";
const STANDARD_FIELDS: [&str; 5] = [
    fields::TITLE,
    fields::USERNAME,
    fields::PASSWORD,
    fields::URL,
    fields::NOTES,
];

/// Открытая база: расшифрованные данные и ключ, нужный для сохранения.
#[derive(Clone)]
pub struct OpenVault {
    pub db: Database,
    pub key: VaultKey,
    pub source_hash: String,
}

pub struct Vault {
    generation: Uuid,
    draft: Option<Draft>,
    editor: Option<Zeroizing<String>>,
    editor_session: Uuid,
    editor_sequence: u64,
    recovery_conflict: bool,
    uses_key_file: Option<bool>,
    pub id: String,
    pub path: PathBuf,
    pub name: String,
    pub version: Option<DatabaseVersion>,
    pub open: Option<OpenVault>,
    pub dirty: bool,
    /// Растёт при каждом изменении; позволяет понять, что запись файла устарела.
    pub revision: u64,
}

impl Vault {
    fn set_open(&mut self, open: OpenVault, editor: Option<String>, dirty: bool, conflict: bool) {
        self.version = Some(open.db.config.version.clone());
        self.uses_key_file = Some(open.key.uses_key_file());
        self.generation = Uuid::new_v4();
        self.editor_session = Uuid::new_v4();
        self.editor_sequence = 0;
        self.editor = editor.map(Zeroizing::new);
        self.open = Some(open);
        self.dirty = dirty;
        self.recovery_conflict = conflict;
    }

    fn lock_open(&mut self) {
        self.generation = Uuid::new_v4();
        self.editor_session = Uuid::new_v4();
        self.editor = None;
        self.open = None;
        self.recovery_conflict = false;
    }

    fn touch(&mut self) {
        self.dirty = true;
        self.revision += 1;
        self.generation = Uuid::new_v4();
    }

    fn display_name(&self) -> &str {
        self.open.as_ref()
            .and_then(|open| open.db.meta.database_name.as_deref())
            .filter(|name| !name.trim().is_empty())
            .unwrap_or(&self.name)
    }

    fn info(&self) -> VaultInfo {
        let target = target_minor();
        let (can_save, needs_upgrade) = match &self.version {
            Some(DatabaseVersion::KDB4(minor)) if *minor == target => (true, false),
            Some(DatabaseVersion::KDB4(minor)) if *minor < target => (true, true),
            _ => (false, false),
        };

        VaultInfo {
            id: self.id.clone(),
            path: self.path.to_string_lossy().to_string(),
            name: self.display_name().to_owned(),
            locked: self.open.is_none(),
            dirty: self.dirty,
            volatile_draft: self.draft.is_some(),
            format: self.version.as_ref().map(|v| v.to_string()),
            can_save,
            needs_upgrade,
            missing: !self.path.exists(),
            entry_count: self.open.as_ref().map(|o| visible_entry_count(&o.db)),
            group_count: self.open.as_ref().map(|o| o.db.num_groups()),
            uses_key_file: self.uses_key_file,
        }
    }
}

pub struct PreparedSave {
    pub path: PathBuf,
    pub data: Vec<u8>,
    pub revision: u64,
    pub previous_version: Option<DatabaseVersion>,
}

pub(crate) struct CredentialChange {
    pub(crate) path: PathBuf,
    generation: Uuid,
    pub(crate) open: OpenVault,
}

pub(crate) struct PreparedCredentialChange {
    generation: Uuid,
    source_hash: String,
    open: OpenVault,
    data: Vec<u8>,
}

#[derive(Default)]
pub struct Registry {
    vaults: Vec<Vault>,
    recovery: Option<RecoveryStore>,
}

#[derive(serde::Deserialize)]
pub struct EditorCheckpoint {
    session: Uuid,
    sequence: u64,
}

impl Registry {
    pub fn with_recovery(dir: PathBuf) -> Self {
        Self {
            recovery: Some(RecoveryStore::new(dir)),
            ..Self::default()
        }
    }

    fn persist_recovery(&self, id: &str, saved_hash: Option<&str>) -> AppResult<()> {
        let Some(store) = &self.recovery else {
            return Ok(());
        };
        let vault = self.get(id)?;
        let open = vault.open.as_ref().ok_or_else(AppError::locked)?;
        if vault.editor.as_ref().is_some_and(|text| text.len() > MAX_EDITOR_BYTES) {
            return Err(AppError::new("recovery_too_large", "Черновик редактора слишком велик."));
        }
        if vault.dirty || vault.editor.is_some() {
            let draft = Draft::seal(
                id,
                open,
                vault.dirty,
                vault.editor.as_deref().map(String::as_str),
                saved_hash,
            )?;
            store.write(id, &draft)
        } else {
            store.remove(id)
        }
    }

    /// A mutation is acknowledged only after its recovery record is replaced.
    /// Keep the previous state available in case creating the record fails.
    pub fn mutate<T>(
        &mut self,
        id: &str,
        editor: Option<EditorCheckpoint>,
        apply: impl FnOnce(&mut Self) -> AppResult<T>,
    ) -> AppResult<T> {
        if self.recovery.is_none() && editor.is_none() {
            self.get(id)?;
            return apply(self);
        }
        self.mutate_with_rollback(id, editor, apply)
    }

    fn mutate_with_rollback<T>(
        &mut self,
        id: &str,
        editor: Option<EditorCheckpoint>,
        apply: impl FnOnce(&mut Self) -> AppResult<T>,
    ) -> AppResult<T> {
        let vault = self.get(id)?;
        if let Some(editor) = &editor {
            if vault.open.is_none()
                || vault.editor_session != editor.session
                || vault.editor_sequence >= editor.sequence
            {
                return Err(stale());
            }
        }
        let previous = (
            vault.open.clone(),
            vault.generation,
            vault.revision,
            vault.dirty,
            vault.editor.clone(),
            vault.editor_sequence,
        );
        let result = apply(self).and_then(|output| {
            if let Some(editor) = editor {
                let vault = self.get_mut(id)?;
                vault.editor = None;
                vault.editor_sequence = editor.sequence;
            }
            self.persist_recovery(id, None)?;
            Ok(output)
        });
        if result.is_err() {
            let vault = self.get_mut(id)?;
            (
                vault.open,
                vault.generation,
                vault.revision,
                vault.dirty,
                vault.editor,
                vault.editor_sequence,
            ) = previous;
        }
        result
    }

    pub fn checkpoint_editor(
        &mut self,
        id: &str,
        session: Uuid,
        sequence: u64,
        editor: Option<Zeroizing<String>>,
    ) -> AppResult<()> {
        let vault = self.get(id)?;
        if vault.open.is_none() || vault.editor_session != session || sequence <= vault.editor_sequence {
            return Err(stale());
        }
        if editor.as_ref().is_some_and(|text| text.len() > MAX_EDITOR_BYTES) {
            return Err(AppError::new("recovery_too_large", "Черновик редактора слишком велик."));
        }
        if vault.editor == editor {
            self.get_mut(id)?.editor_sequence = sequence;
            return Ok(());
        }
        let previous = std::mem::replace(&mut self.get_mut(id)?.editor, editor);
        if let Err(error) = self.persist_recovery(id, None) {
            self.get_mut(id)?.editor = previous;
            return Err(error);
        }
        let vault = self.get_mut(id)?;
        vault.editor_sequence = sequence;
        vault.generation = Uuid::new_v4();
        Ok(())
    }

    pub fn checkpoint_before_save(&self, id: &str, hash: &str) -> AppResult<()> {
        self.persist_recovery(id, Some(hash))
    }

    pub fn discard_open_recovery(&mut self) -> AppResult<Vec<VaultInfo>> {
        if let Some(store) = &self.recovery {
            store.remove_many(
                self.vaults
                    .iter()
                    .filter(|vault| vault.open.is_some())
                    .map(|vault| vault.id.as_str()),
            )?;
        }
        for vault in &mut self.vaults {
            if vault.open.is_some() {
                vault.draft = None;
            }
        }
        // Invalidate unlocks that were already in flight for locked vaults.
        Ok(self.lock_all())
    }

    pub(crate) fn check_volatile_drafts(&self) -> AppResult<()> {
        if self.vaults.iter().any(|vault| vault.draft.is_some()) {
            return Err(AppError::new(
                "volatile_draft",
                "Черновик доступен только в памяти. Перед выходом разблокируйте базу и сохраните правки или удалите черновик.",
            ));
        }
        Ok(())
    }

    pub fn prepare_clean_exit(&mut self) -> AppResult<()> {
        if self.vaults.iter().any(|vault| vault.open.is_some() && vault.dirty) {
            return Err(AppError::new("dirty", "Сначала сохраните изменения открытых баз"));
        }
        if let Some(store) = &self.recovery {
            store.remove_many(
                self.vaults
                    .iter()
                    .filter(|vault| vault.open.is_some() && vault.editor.is_some())
                    .map(|vault| vault.id.as_str()),
            )?;
        }
        self.lock_all();
        Ok(())
    }

    pub fn discard_recovery(&mut self, id: &str) -> AppResult<VaultInfo> {
        self.get(id)?;
        if let Some(store) = &self.recovery {
            store.remove(id)?;
        }
        let vault = self.get_mut(id)?;
        vault.draft = None;
        vault.lock_open();
        vault.dirty = false;
        Ok(vault.info())
    }

    pub fn paths(&self) -> Vec<PathBuf> {
        self.vaults.iter().map(|v| v.path.clone()).collect()
    }

    pub(crate) fn has_registered_path(&self, path: &Path) -> bool {
        self.vaults.iter().any(|vault| crate::fsutil::same_destination(&vault.path, path))
    }

    pub fn list(&self) -> Vec<VaultInfo> {
        self.vaults.iter().map(Vault::info).collect()
    }

    fn get(&self, id: &str) -> AppResult<&Vault> {
        self.vaults
            .iter()
            .find(|v| v.id == id)
            .ok_or_else(|| AppError::not_found("база"))
    }

    fn get_mut(&mut self, id: &str) -> AppResult<&mut Vault> {
        self.vaults
            .iter_mut()
            .find(|v| v.id == id)
            .ok_or_else(|| AppError::not_found("база"))
    }

    pub fn path_of(&self, id: &str) -> AppResult<PathBuf> {
        Ok(self.get(id)?.path.clone())
    }

    /// Ключ открытой базы: нужен синхронизации для слияния и перечитывания файла.
    pub fn key_of(&self, id: &str) -> Option<VaultKey> {
        self.get(id).ok()?.open.as_ref().map(|open| open.key.clone())
    }

    pub(crate) fn uses_key_file(&self, id: &str) -> AppResult<Option<bool>> {
        Ok(self.get(id)?.uses_key_file)
    }

    pub(crate) fn recovery_directory(&self) -> Option<&Path> {
        self.recovery.as_ref().map(RecoveryStore::directory)
    }

    pub fn is_dirty(&self, id: &str) -> bool {
        self.get(id).is_ok_and(|vault| vault.dirty || vault.editor.is_some())
    }

    pub fn has_open_changes(&self) -> bool {
        self.vaults
            .iter()
            .any(|vault| vault.open.is_some() && (vault.dirty || vault.editor.is_some()))
    }

    pub fn name_of(&self, id: &str) -> String {
        self.get(id).map(|vault| vault.name.clone()).unwrap_or_default()
    }

    /// Регистрирует файл базы (пока заблокированной). Повторное добавление того же пути
    /// возвращает уже существующую запись.
    pub fn add(&mut self, path: &Path) -> AppResult<VaultInfo> {
        self.add_path(path, false)
    }

    pub(crate) fn add_saved_path(&mut self, path: &Path) -> AppResult<VaultInfo> {
        self.add(path).or_else(|error| {
            if path.is_absolute() && crate::backups::list_at(path).is_ok_and(|rows| !rows.is_empty()) {
                self.add_path(path, true)
            } else {
                Err(error)
            }
        })
    }

    fn add_path(&mut self, path: &Path, backup_only: bool) -> AppResult<VaultInfo> {
        let path = if backup_only || (path.is_absolute() && self.has_recovery(&path.to_string_lossy())) {
            path.to_owned()
        } else {
            fs::canonicalize(path).map_err(|_| AppError::new("io", format!("Файл недоступен: {}", path.display())))?
        };
        let id = path.to_string_lossy().to_string();
        if let Some(existing) = self.vaults.iter().find(|v| v.id == id) {
            return Ok(existing.info());
        }

        let dirty = self.has_recovery(&id);
        let version = match read_format(&path) {
            Ok(version @ (DatabaseVersion::KDB3(_) | DatabaseVersion::KDB4(_))) => Some(version),
            _ if dirty || backup_only => None,
            Ok(_) => {
                return Err(AppError::new(
                    "bad_format",
                    "Поддерживаются только файлы KDBX 3.x и 4.x",
                ));
            }
            Err(error) => return Err(error),
        };

        let name = path
            .file_stem()
            .map(|s| s.to_string_lossy().to_string())
            .unwrap_or_else(|| id.clone());

        let vault = Vault {
            generation: Uuid::new_v4(),
            draft: None,
            editor: None,
            editor_session: Uuid::new_v4(),
            editor_sequence: 0,
            recovery_conflict: false,
            uses_key_file: None,
            id,
            name,
            path,
            version,
            open: None,
            dirty,
            revision: 0,
        };
        let info = vault.info();
        self.vaults.push(vault);
        Ok(info)
    }

    pub fn remove(&mut self, id: &str) -> AppResult<()> {
        let index = self
            .vaults
            .iter()
            .position(|v| v.id == id)
            .ok_or_else(|| AppError::not_found("база"))?;
        if let Some(store) = &self.recovery {
            store.remove(id)?;
        }
        self.vaults.remove(index);
        Ok(())
    }

    pub fn install(&mut self, id: &str, open: OpenVault) -> AppResult<VaultInfo> {
        let vault = self.get_mut(id)?;
        vault.draft = None;
        vault.set_open(open, None, false, false);
        Ok(vault.info())
    }

    /// Регистрирует только что созданную базу как уже открытую.
    pub fn install_new(&mut self, path: PathBuf, open: OpenVault) -> AppResult<VaultInfo> {
        let id = path.to_string_lossy().to_string();
        if self.vaults.iter().any(|vault| vault.id == id) {
            return Err(AppError::invalid("Этот файл уже открыт в приложении"));
        }

        let name = path
            .file_stem()
            .map(|stem| stem.to_string_lossy().to_string())
            .unwrap_or_else(|| id.clone());
        let version = Some(open.db.config.version.clone());

        let vault = Vault {
            generation: Uuid::new_v4(),
            draft: None,
            editor: None,
            editor_session: Uuid::new_v4(),
            editor_sequence: 0,
            recovery_conflict: false,
            uses_key_file: Some(open.key.uses_key_file()),
            id,
            name,
            path,
            version,
            open: Some(open),
            dirty: false,
            revision: 0,
        };
        let info = vault.info();
        self.vaults.push(vault);
        Ok(info)
    }

    pub fn generation(&self, id: &str) -> AppResult<Uuid> {
        Ok(self.get(id)?.generation)
    }

    pub fn check_generation(&self, id: &str, generation: Uuid) -> AppResult<()> {
        if self.generation(id)? != generation {
            return Err(stale());
        }
        Ok(())
    }

    pub fn begin_unlock(&self, id: &str) -> AppResult<(Uuid, PathBuf, Option<Draft>)> {
        let vault = self.get(id)?;
        if vault.open.is_some() {
            return Err(AppError::invalid("База уже открыта"));
        }
        let draft = match (&vault.draft, &self.recovery) {
            (Some(draft), _) => Some(draft.clone()),
            (None, Some(store)) => store.load(id)?,
            _ => None,
        };
        Ok((vault.generation, vault.path.clone(), draft))
    }

    pub fn finish_unlock(
        &mut self,
        id: &str,
        generation: Uuid,
        opened: (OpenVault, Option<String>, bool),
    ) -> AppResult<VaultSnapshot> {
        self.check_generation(id, generation)?;
        let (open, editor, dirty) = opened;
        let vault = self.get_mut(id)?;
        let conflict = vault.dirty && crate::fsutil::check_file(&vault.path, &open.source_hash).is_err();
        vault.draft = None;
        vault.set_open(open, editor.clone(), dirty, conflict);
        // Clear an already committed recovery record that survived a crash.
        if !dirty && editor.is_none() {
            let _ = self.persist_recovery(id, None);
        }
        let mut snap = self.snapshot(id)?;
        snap.editor_draft = editor;
        Ok(snap)
    }

    pub fn idle_lock(&mut self, editor_id: Option<&str>, editor: Option<&str>) -> AppResult<Vec<VaultInfo>> {
        self.seal_open(|vault| {
            (Some(vault.id.as_str()) == editor_id).then_some(editor)
        })
    }

    pub(crate) fn seal_for_os(
        &mut self,
        editor: Option<(&str, Uuid, u64, Option<&str>)>,
    ) -> AppResult<Vec<VaultInfo>> {
        self.seal_open(|vault| {
            let (id, session, sequence, text) = editor?;
            (id == vault.id && session == vault.editor_session && sequence > vault.editor_sequence).then_some(text)
        })
    }

    fn seal_open<'a>(
        &mut self,
        editor: impl Fn(&Vault) -> Option<Option<&'a str>>,
    ) -> AppResult<Vec<VaultInfo>> {
        let mut sealed = Vec::new();
        for vault in &self.vaults {
            let Some(open) = vault.open.as_ref() else { continue };
            let text = editor(vault).unwrap_or_else(|| vault.editor.as_deref().map(String::as_str));
            if vault.dirty || text.is_some() {
                let draft = Draft::seal(&vault.id, open, vault.dirty, text, None)?;
                sealed.push((
                    vault.id.clone(),
                    Some(draft),
                    text.is_none_or(|text| text.len() <= MAX_EDITOR_BYTES),
                ));
            } else {
                sealed.push((vault.id.clone(), None, true));
            }
        }
        for (id, draft, fits) in sealed {
            let written = self.recovery.as_ref().is_some_and(|store| match &draft {
                Some(draft) => fits && store.write(&id, draft).is_ok(),
                None => store.remove(&id).is_ok(),
            });
            let has_recovery = self.has_recovery(&id);
            let vault = self.get_mut(&id)?;
            // Lock with the latest encrypted copy in memory if the disk is
            // unavailable or the form exceeds the durable editor limit.
            vault.draft = if written { None } else { draft };
            vault.dirty = vault.draft.is_some() || has_recovery;
        }
        for vault in &mut self.vaults {
            vault.lock_open();
        }
        Ok(self.list())
    }

    fn has_recovery(&self, id: &str) -> bool {
        self.recovery.as_ref().is_some_and(|store| store.has(id))
    }

    pub(crate) fn draft_source_hash(&self, id: &str) -> AppResult<Option<String>> {
        let vault = self.get(id)?;
        let draft = match (&vault.draft, &self.recovery) {
            (Some(draft), _) => Some(draft.clone()),
            (None, Some(store)) if vault.open.is_none() => store.load(id)?,
            _ => None,
        };
        Ok(draft.map(|draft| draft.source_hash))
    }

    pub fn source_hash(&self, id: &str) -> AppResult<Option<&str>> {
        Ok(self.get(id)?.open.as_ref().map(|o| o.source_hash.as_str()))
    }

    pub(crate) fn begin_credential_change(&self, id: &str) -> AppResult<CredentialChange> {
        let vault = self.get(id)?;
        let open = vault.open.clone().ok_or_else(AppError::locked)?;
        Ok(CredentialChange {
            path: vault.path.clone(),
            generation: vault.generation,
            open,
        })
    }

    pub(crate) fn commit_credential_change(
        &mut self,
        id: &str,
        prepared: PreparedCredentialChange,
        retention: usize,
        before_replace: impl FnOnce(&VaultKey) -> AppResult<()>,
    ) -> AppResult<VaultInfo> {
        self.check_generation(id, prepared.generation)?;
        let vault = self.get(id)?;
        let path = vault.path.clone();
        crate::fsutil::check_file(&path, &prepared.source_hash)?;
        let stage = self.recovery.as_ref().filter(|store| vault.editor.is_some() || store.has(id));
        if let Some(store) = stage {
            let editor = vault.editor.as_ref().map(|text| text.as_str());
            let draft = Draft::seal(id, &prepared.open, false, editor, None)?;
            store.stage_rotation(id, &prepared.source_hash, &draft)?;
        }
        let replaced = crate::fsutil::replace_vault_checked_with(
            &path,
            &prepared.data,
            &prepared.source_hash,
            retention,
            || before_replace(&prepared.open.key),
        );
        if let Err(error) = replaced {
            if let Some(store) = stage {
                store.cancel_rotation(id);
            }
            return Err(error);
        }
        let durable = crate::fsutil::sync_parent(&path);
        if let Some(store) = stage && durable {
            store.complete_rotation(id, vault.editor.is_some());
        }
        let vault = self.get_mut(id)?;
        vault.uses_key_file = Some(prepared.open.key.uses_key_file());
        vault.version = Some(prepared.open.db.config.version.clone());
        vault.open = Some(prepared.open);
        vault.draft = None;
        vault.dirty = false;
        vault.recovery_conflict = false;
        vault.revision += 1;
        vault.generation = Uuid::new_v4();
        Ok(vault.info())
    }

    pub fn lock(&mut self, id: &str) -> AppResult<VaultInfo> {
        let vault = self.get_mut(id)?;
        if vault.open.is_some() {
            vault.dirty = false;
        }
        vault.lock_open();
        Ok(vault.info())
    }

    pub fn lock_all(&mut self) -> Vec<VaultInfo> {
        for vault in &mut self.vaults {
            if vault.open.is_some() {
                vault.dirty = false;
            }
            vault.lock_open();
        }
        self.list()
    }

    pub fn snapshot(&self, id: &str) -> AppResult<VaultSnapshot> {
        let vault = self.get(id)?;
        let open = vault.open.as_ref().ok_or_else(AppError::locked)?;
        let db = &open.db;
        let bin = recycle_bin_id(db);
        let mut entries = Vec::with_capacity(db.num_entries());
        let mut root = walk_group(db.root(), Vec::new(), bin, &mut entries);

        // Корзина не входит в «Все записи»: её содержимое показывается только в самой корзине.
        if let Some(bin_group) = root.children.iter().find(|child| child.is_recycle_bin) {
            root.entry_count = root.entry_count.saturating_sub(bin_group.entry_count);
        }

        Ok(VaultSnapshot {
            vault: vault.info(),
            root,
            entries,
            recycle_bin_enabled: db.meta.recyclebin_enabled == Some(true),
            editor_draft: None,
            editor_session: vault.editor_session,
            recovery_conflict: vault.recovery_conflict,
            recycle_bin_id: bin.map(|b| b.uuid().to_string()),
        })
    }

    pub fn entry_detail(&self, vault_id: &str, entry_id: &str) -> AppResult<EntryDetail> {
        let vault = self.get(vault_id)?;
        let open = vault.open.as_ref().ok_or_else(AppError::locked)?;
        entry_detail(&open.db, parse_entry_id(entry_id)?)
    }

    pub fn create_entry(&mut self, vault_id: &str, group_id: &str, input: &EntryInput) -> AppResult<EntryDetail> {
        let vault = self.get_mut(vault_id)?;
        let open = vault.open.as_mut().ok_or_else(AppError::locked)?;
        let group = parse_group_id(group_id)?;
        check_destination(&open.db, group)?;
        let validated = validate_entry_input(input)?;

        let id = {
            let mut group = open.db.group_mut(group).ok_or_else(|| AppError::not_found("группа"))?;
            let mut entry = group.add_entry();
            entry.set_icon_builtin(0);
            apply_validated(&mut entry, input, validated);
            entry.id()
        };

        let detail = entry_detail(&open.db, id)?;
        vault.touch();
        Ok(detail)
    }

    pub fn update_entry(&mut self, vault_id: &str, entry_id: &str, input: &EntryInput) -> AppResult<EntryDetail> {
        self.update_and_move(vault_id, entry_id, input, None)
    }

    pub fn update_and_move(
        &mut self,
        vault_id: &str,
        entry_id: &str,
        input: &EntryInput,
        group_id: Option<&str>,
    ) -> AppResult<EntryDetail> {
        let vault = self.get_mut(vault_id)?;
        let open = vault.open.as_mut().ok_or_else(AppError::locked)?;
        let id = parse_entry_id(entry_id)?;
        let validated = validate_entry_input(input)?;
        let target = group_id.map(parse_group_id).transpose()?;
        if let Some(group) = target {
            check_destination(&open.db, group)?;
        }
        let mut entry = open.db.entry_mut(id).ok_or_else(|| AppError::not_found("запись"))?;
        let mut result = Ok(());
        entry.edit_tracking(|tracked| {
            if let Some(group) = target {
                result = tracked.move_to(group).map_err(|_| AppError::not_found("группа"));
            }
            if result.is_ok() {
                apply_validated(&mut tracked.as_mut(), input, validated);
            }
        });
        result?;
        vault.touch();
        self.entry_detail(vault_id, entry_id)
    }

    pub fn set_favorite(&mut self, vault_id: &str, entry_id: &str, favorite: bool) -> AppResult<()> {
        let vault = self.get_mut(vault_id)?;
        let open = vault.open.as_mut().ok_or_else(AppError::locked)?;
        let id = parse_entry_id(entry_id)?;
        let entry = active_entry(&open.db, id)?;
        if entry_favorite(&entry) == favorite {
            return Ok(());
        }

        let mut entry = open.db.entry_mut(id).ok_or_else(|| AppError::not_found("запись"))?;
        entry.edit_tracking(|tracked| {
            let mut current = tracked.as_mut();
            let now = Times::now();
            set_entry_favorite(&mut current, favorite, now);
            current.times.last_modification = Some(now);
        });
        vault.touch();
        Ok(())
    }

    pub fn delete_entry(&mut self, vault_id: &str, entry_id: &str) -> AppResult<()> {
        let vault = self.get_mut(vault_id)?;
        let open = vault.open.as_mut().ok_or_else(AppError::locked)?;
        let id = parse_entry_id(entry_id)?;

        // Корзина создаётся при первом удалении, если она включена в настройках базы.
        let bin = ensure_recycle_bin(&mut open.db);
        let inside_bin = {
            let entry = open.db.entry(id).ok_or_else(|| AppError::not_found("запись"))?;
            in_recycle_bin(&open.db, entry.parent().id(), bin)
        };

        match bin {
            Some(bin_id) if !inside_bin => {
                let mut entry = open.db.entry_mut(id).ok_or_else(|| AppError::not_found("запись"))?;
                let mut result = Ok(());
                entry.edit_tracking(|tracked| {
                    result = tracked
                        .move_to(bin_id)
                        .map_err(|_| AppError::not_found("группа корзины"));
                });
                result?;
            }
            _ => {
                // Окончательное удаление: помечаем в DeletedObjects, как это делает KeePass.
                open.db.deleted_objects.insert(id.uuid(), Some(Times::now()));
                open.db
                    .entry_mut(id)
                    .ok_or_else(|| AppError::not_found("запись"))?
                    .remove();
            }
        }

        vault.touch();
        Ok(())
    }

    pub fn move_entry(&mut self, vault_id: &str, entry_id: &str, group_id: &str) -> AppResult<EntryDetail> {
        let vault = self.get_mut(vault_id)?;
        let open = vault.open.as_mut().ok_or_else(AppError::locked)?;
        let id = parse_entry_id(entry_id)?;
        let target = parse_group_id(group_id)?;
        check_destination(&open.db, target)?;

        let mut entry = open.db.entry_mut(id).ok_or_else(|| AppError::not_found("запись"))?;
        let mut result = Ok(());
        entry.edit_tracking(|tracked| {
            result = tracked.move_to(target).map_err(|_| AppError::not_found("группа"));
        });
        result?;

        let detail = entry_detail(&open.db, id)?;
        vault.touch();
        Ok(detail)
    }

    pub fn restore_entry(&mut self, vault_id: &str, entry_id: &str, index: usize) -> AppResult<EntryDetail> {
        let vault = self.get_mut(vault_id)?;
        let open = vault.open.as_mut().ok_or_else(AppError::locked)?;
        let id = parse_entry_id(entry_id)?;

        let (old_fields, old_tags, old_times, old_favorite) = {
            let entry = open.db.entry(id).ok_or_else(|| AppError::not_found("запись"))?;
            let old = entry
                .historical(index)
                .ok_or_else(|| AppError::not_found("версия истории"))?;
            (
                old.fields.clone(),
                old.tags.clone(),
                old.times.clone(),
                entry_favorite(&old),
            )
        };

        let mut entry = open.db.entry_mut(id).ok_or_else(|| AppError::not_found("запись"))?;
        entry.edit_tracking(|tracked| {
            let mut current = tracked.as_mut();
            current.fields = old_fields;
            current.tags = old_tags;
            current.times.expiry = old_times.expiry;
            current.times.expires = old_times.expires;
            let now = Times::now();
            if entry_favorite(&current) != old_favorite {
                set_entry_favorite(&mut current, old_favorite, now);
            }
            current.times.last_modification = Some(now);
        });

        let detail = entry_detail(&open.db, id)?;
        vault.touch();
        Ok(detail)
    }

    pub fn create_group(&mut self, vault_id: &str, parent_id: &str, name: &str) -> AppResult<VaultSnapshot> {
        let name = name.trim();
        if name.is_empty() {
            return Err(AppError::invalid("Название группы не может быть пустым"));
        }

        let vault = self.get_mut(vault_id)?;
        let open = vault.open.as_mut().ok_or_else(AppError::locked)?;
        let parent = parse_group_id(parent_id)?;
        check_destination(&open.db, parent)?;

        {
            let mut group = open.db.group_mut(parent).ok_or_else(|| AppError::not_found("группа"))?;
            group.add_group().edit(|g| {
                g.name = name.to_string();
            });
        }

        vault.touch();
        self.snapshot(vault_id)
    }

    pub fn rename_group(&mut self, vault_id: &str, group_id: &str, name: &str) -> AppResult<VaultSnapshot> {
        let name = name.trim();
        if name.is_empty() {
            return Err(AppError::invalid("Название группы не может быть пустым"));
        }

        let vault = self.get_mut(vault_id)?;
        let open = vault.open.as_mut().ok_or_else(AppError::locked)?;
        let id = parse_group_id(group_id)?;

        open.db
            .group_mut(id)
            .ok_or_else(|| AppError::not_found("группа"))?
            .edit(|g| {
                g.name = name.to_string();
                g.times.last_modification = Some(Times::now());
            });

        vault.touch();
        self.snapshot(vault_id)
    }

    /// Восстанавливаем целую ветку, включая вложенные записи. Назначение вне
    /// корзины исключает перенос в себя или в собственную подгруппу.
    pub fn restore_group(&mut self, vault_id: &str, group_id: &str, parent_id: &str) -> AppResult<VaultSnapshot> {
        let vault = self.get_mut(vault_id)?;
        let open = vault.open.as_mut().ok_or_else(AppError::locked)?;
        let id = parse_group_id(group_id)?;
        let parent = parse_group_id(parent_id)?;
        let bin = recycle_bin_id(&open.db);
        if bin == Some(id) || !in_recycle_bin(&open.db, id, bin) {
            return Err(AppError::invalid("Выберите удалённую группу в корзине"));
        }
        check_destination(&open.db, parent)?;
        open.db
            .group_mut(id)
            .ok_or_else(|| AppError::not_found("группа"))?
            .track_changes()
            .move_to(parent)
            .map_err(|_| AppError::invalid("Не удалось восстановить группу"))?;
        vault.touch();
        self.snapshot(vault_id)
    }

    pub fn delete_group(&mut self, vault_id: &str, group_id: &str) -> AppResult<VaultSnapshot> {
        let vault = self.get_mut(vault_id)?;
        let open = vault.open.as_mut().ok_or_else(AppError::locked)?;
        let id = parse_group_id(group_id)?;

        if recycle_bin_id(&open.db) == Some(id) {
            return Err(AppError::invalid("Саму корзину удалить нельзя"));
        }
        if open.db.root().id() == id {
            return Err(AppError::invalid("Корневую группу удалить нельзя"));
        }

        let bin = ensure_recycle_bin(&mut open.db);
        let inside_bin = in_recycle_bin(&open.db, id, bin);

        match bin {
            Some(bin_id) if bin_id != id && !inside_bin => {
                open.db
                    .group_mut(id)
                    .ok_or_else(|| AppError::not_found("группа"))?
                    .track_changes()
                    .move_to(bin_id)
                    .map_err(|_| AppError::invalid("Не удалось переместить группу в корзину"))?;
            }
            _ => {
                // Записываем удаление всех дочерних объектов. GroupMut::remove
                // также очищает ссылки на пользовательские иконки и метаданные.
                let mut deleted = Vec::new();
                collect_group_objects(
                    open.db.group(id).ok_or_else(|| AppError::not_found("группа"))?,
                    &mut deleted,
                );
                let now = Times::now();
                for uuid in deleted {
                    open.db.deleted_objects.insert(uuid, Some(now));
                }
                open.db
                    .group_mut(id)
                    .ok_or_else(|| AppError::not_found("группа"))?
                    .remove();
            }
        }

        vault.touch();
        self.snapshot(vault_id)
    }

    /// Сериализует базу в буфер. Запись файла выполняется вне блокировки.
    pub fn prepare_save(&mut self, id: &str, allow_upgrade: bool) -> AppResult<PreparedSave> {
        let vault = self.get_mut(id)?;
        let previous_version = vault.version.clone();
        let open = vault.open.as_mut().ok_or_else(AppError::locked)?;
        crate::fsutil::check_file(&vault.path, &open.source_hash)?;

        prepare_in_place(&mut open.db, allow_upgrade)?;
        let data = match serialize_verified(&open.db, open.key.database_key()) {
            Ok(data) => data,
            Err(error) => {
                if let Some(version) = previous_version {
                    open.db.config.version = version;
                }
                return Err(error);
            }
        };
        Ok(PreparedSave {
            path: vault.path.clone(),
            data,
            revision: vault.revision,
            previous_version,
        })
    }

    pub fn mark_saved(&mut self, id: &str, revision: u64) -> AppResult<VaultInfo> {
        let vault = self.get_mut(id)?;
        let hash = sha256_hex(&fs::read(&vault.path)?);
        self.mark_saved_hash(id, revision, hash)
    }

    pub fn mark_saved_hash(&mut self, id: &str, revision: u64, hash: String) -> AppResult<VaultInfo> {
        let vault = self.get_mut(id)?;
        if vault.revision == revision {
            if let Some(open) = &mut vault.open {
                open.source_hash = hash;
            }
            vault.generation = Uuid::new_v4();
            vault.version = vault.open.as_ref().map(|o| o.db.config.version.clone());
            vault.dirty = false;
            vault.recovery_conflict = false;
            // Keep the pre-save record until the replacement's directory entry
            // is durable. A restart can reconcile the authenticated target hash.
            if crate::fsutil::sync_parent(&vault.path) {
                let _ = self.persist_recovery(id, None);
            }
        }
        Ok(self.get(id)?.info())
    }

    pub fn restore_version(&mut self, id: &str, version: Option<DatabaseVersion>) {
        if let Ok(vault) = self.get_mut(id) {
            if let (Some(open), Some(old)) = (&mut vault.open, &version) {
                open.db.config.version = old.clone();
            }
            vault.version = version;
        }
    }

    /// Готовит копию базы в формате KDBX 4.1 по новому пути и регистрирует её
    /// как уже открытую. Исходная база остаётся без изменений.
    pub fn prepare_save_as(&mut self, id: &str, dest: &Path) -> AppResult<(PreparedSave, VaultInfo)> {
        let (mut db, key) = {
            let vault = self.get(id)?;
            let open = vault.open.as_ref().ok_or_else(AppError::locked)?;
            (open.db.clone(), open.key.clone())
        };

        let target = target_minor();
        match db.config.version {
            DatabaseVersion::KDB4(minor) if minor == target => {}
            DatabaseVersion::KDB4(minor) if minor < target => {
                db.upgrade()
                    .map_err(|e| AppError::new("save_failed", format!("Не удалось обновить формат базы: {e}")))?;
            }
            DatabaseVersion::KDB3(_) => {
                // KDBX 3.x нельзя сохранить напрямую, но можно сконвертировать в 4.1:
                // вложения и таймштампы переводятся в новый формат при сериализации.
                db.config.version = CURRENT_TARGET_DATABASE_VERSION;
            }
            _ => {
                return Err(AppError::new("bad_format", "Этот формат нельзя сохранить как KDBX"));
            }
        }

        let data = serialize_verified(&db, key.database_key())?;

        let new_id = dest.to_string_lossy().to_string();
        if self.has_registered_path(dest) {
            return Err(AppError::invalid("Этот файл уже открыт в приложении"));
        }

        let name = dest
            .file_stem()
            .map(|s| s.to_string_lossy().to_string())
            .unwrap_or_else(|| new_id.clone());
        let version = db.config.version.clone();

        let vault = Vault {
            generation: Uuid::new_v4(),
            draft: None,
            editor: None,
            editor_session: Uuid::new_v4(),
            editor_sequence: 0,
            recovery_conflict: false,
            uses_key_file: Some(key.uses_key_file()),
            id: new_id,
            name,
            path: dest.to_path_buf(),
            version: Some(version),
            open: Some(OpenVault {
                db,
                key,
                source_hash: sha256_hex(&data),
            }),
            dirty: false,
            revision: 0,
        };
        let info = vault.info();
        self.vaults.push(vault);

        Ok((
            PreparedSave {
                path: dest.to_path_buf(),
                data,
                revision: 0,
                previous_version: None,
            },
            info,
        ))
    }

    /// Поиск по всем разблокированным базам.
    pub fn search(&self, query: &str, limit: usize) -> Vec<SearchHit> {
        self.search_with_filters(query, &SearchFilters::default(), limit)
    }

    /// Поиск по записям и отдельным доступам к серверам, без защищённых полей.
    pub fn search_with_filters(&self, query: &str, filters: &SearchFilters, limit: usize) -> Vec<SearchHit> {
        let needle = query.trim().to_lowercase();
        if limit == 0
            || (needle.is_empty()
                && filters.vault_id.is_none()
                && filters.kind.is_none()
                && filters.tag.is_none()
                && filters.protocol.is_none()
                && filters.expiry.is_none())
        {
            return Vec::new();
        }

        let now = Times::now();
        let mut hits = Vec::new();
        for vault in &self.vaults {
            let Some(open) = &vault.open else { continue };
            if filters.vault_id.as_ref().is_some_and(|id| id != &vault.id) {
                continue;
            }
            let mut paths: HashMap<GroupId, Vec<String>> = HashMap::new();

            let bin = recycle_bin_id(&open.db);
            for entry in open.db.iter_all_entries() {
                let kind = resolved_kind(&entry);
                if filters.kind.as_ref().is_some_and(|filter| filter != &kind)
                    || filters.tag.as_ref().is_some_and(|tag| {
                        !entry
                            .tags
                            .iter()
                            .any(|value| value.to_lowercase() == tag.to_lowercase())
                    })
                    || filters
                        .expiry
                        .is_some_and(|filter| !expiry_matches(&entry.times, filter, now))
                {
                    continue;
                }
                let parent = entry.parent();
                if in_recycle_bin(&open.db, parent.id(), bin) {
                    continue;
                }
                let matches = search_access_matches(&entry, &kind, &needle, filters.protocol.as_deref());
                if matches.is_empty() {
                    continue;
                }
                let path = paths
                    .entry(parent.id())
                    .or_insert_with(|| group_path(&open.db, parent.id()))
                    .clone();

                let mut summary = entry_summary(&entry, path);
                summary.title = text(searchable_text(&entry, fields::TITLE));
                summary.username = text(searchable_text(&entry, fields::USERNAME));
                summary.url = text(searchable_text(&entry, fields::URL));
                for access in matches {
                    hits.push(SearchHit {
                        vault_id: vault.id.clone(),
                        vault_name: vault.display_name().to_owned(),
                        entry: summary.clone(),
                        access,
                    });
                    if hits.len() >= limit {
                        return hits;
                    }
                }
            }
        }
        hits
    }

    pub fn entry_field_for_copy(
        &self,
        vault_id: &str,
        entry_id: &str,
        access_id: Option<&str>,
        field: CopyField,
        expected: Option<&SearchAccess>,
    ) -> AppResult<String> {
        let vault = self.get(vault_id)?;
        let open = vault.open.as_ref().ok_or_else(AppError::locked)?;
        let entry = active_entry(&open.db, parse_entry_id(entry_id)?)?;
        let changed = || AppError::new("access_changed", "Доступ изменился. Обновите результаты поиска");
        if let Some(id) = access_id {
            let expected = expected.ok_or_else(changed)?;
            if resolved_kind(&entry) != "server" || !access_ids(&entry).contains(&id) {
                return Err(changed());
            }
            let addresses = protected_addresses(&entry);
            let access = access_summary(&entry, id, &addresses);
            if access != *expected
                || access_ids(&entry)
                    .into_iter()
                    .filter(|other| *other != id)
                    .any(|other| same_access_identity(&access, &access_summary(&entry, other, &addresses)))
            {
                return Err(changed());
            }
        } else if expected.is_some() {
            return Err(changed());
        }
        let key = match field {
            CopyField::Username => fields::USERNAME,
            CopyField::Password => fields::PASSWORD,
            CopyField::Totp => {
                return totp_code_from_uri(&entry_totp_uri(&entry, access_id)?).map(|result| result.code);
            }
        };
        account_field(&entry, access_id, key)
            .filter(|value| !value.is_empty())
            .map(str::to_string)
            .ok_or_else(|| AppError::new("empty_field", "Поле не заполнено"))
    }

    pub fn totp(&self, vault_id: &str, entry_id: &str) -> AppResult<TotpCode> {
        self.totp_for_access(vault_id, entry_id, None)
    }

    pub fn totp_for_access(&self, vault_id: &str, entry_id: &str, access_id: Option<&str>) -> AppResult<TotpCode> {
        let vault = self.get(vault_id)?;
        let open = vault.open.as_ref().ok_or_else(AppError::locked)?;
        let entry = open
            .db
            .entry(parse_entry_id(entry_id)?)
            .ok_or_else(|| AppError::not_found("запись"))?;

        totp_code_from_uri(&entry_totp_uri(&entry, access_id)?)
    }

    pub fn add_attachment(&mut self, vault_id: &str, entry_id: &str, path: &Path) -> AppResult<EntryDetail> {
        let name = path
            .file_name()
            .map(|n| n.to_string_lossy().to_string())
            .ok_or_else(|| AppError::invalid("Некорректный путь к файлу"))?;
        let data = fs::read(path)?;

        let vault = self.get_mut(vault_id)?;
        let open = vault.open.as_mut().ok_or_else(AppError::locked)?;
        let id = parse_entry_id(entry_id)?;

        let mut entry = open.db.entry_mut(id).ok_or_else(|| AppError::not_found("запись"))?;
        entry.edit_tracking(|tracked| {
            tracked.add_attachment(name, Value::unprotected(data));
        });

        let detail = entry_detail(&open.db, id)?;
        vault.touch();
        Ok(detail)
    }

    pub fn attachment_data(&self, vault_id: &str, entry_id: &str, name: &str) -> AppResult<Vec<u8>> {
        let vault = self.get(vault_id)?;
        let open = vault.open.as_ref().ok_or_else(AppError::locked)?;
        let entry = open
            .db
            .entry(parse_entry_id(entry_id)?)
            .ok_or_else(|| AppError::not_found("запись"))?;
        let attachment = entry
            .attachment_by_name(name)
            .ok_or_else(|| AppError::not_found("вложение"))?;
        Ok(attachment.get().clone())
    }

    pub fn remove_attachment(&mut self, vault_id: &str, entry_id: &str, name: &str) -> AppResult<EntryDetail> {
        let vault = self.get_mut(vault_id)?;
        let open = vault.open.as_mut().ok_or_else(AppError::locked)?;
        let id = parse_entry_id(entry_id)?;

        let mut entry = open.db.entry_mut(id).ok_or_else(|| AppError::not_found("запись"))?;
        entry.edit_tracking(|tracked| {
            tracked.as_mut().remove_attachment_by_name(name);
        });

        let detail = entry_detail(&open.db, id)?;
        vault.touch();
        Ok(detail)
    }
}

fn collect_group_objects(group: GroupRef<'_>, objects: &mut Vec<Uuid>) {
    objects.push(group.id().uuid());
    objects.extend(group.entries().map(|entry| entry.id().uuid()));
    for child in group.groups() {
        collect_group_objects(child, objects);
    }
}

/// Параметры новой базы: KDBX 4.1, AES-256, сжатие GZip, Argon2id
/// (64 МиБ памяти, 3 прохода, 4 потока).
pub fn new_database_config() -> DatabaseConfig {
    let mut config = DatabaseConfig::default();
    config.version = CURRENT_TARGET_DATABASE_VERSION;
    config.outer_cipher_config = OuterCipherConfig::AES256;
    config.compression_config = CompressionConfig::GZip;
    config.inner_cipher_config = InnerCipherConfig::ChaCha20;
    config.kdf_config = KdfConfig::Argon2id {
        iterations: 3,
        memory: 64 * 1024 * 1024,
        parallelism: 4,
        version: argon2::Version::Version13,
    };
    config
}

/// Создаёт пустую базу и сразу отдаёт её открытой вместе с содержимым файла.
/// Запись на диск и регистрация выполняются вызывающим кодом.
pub fn create_database(name: &str, password: &str) -> AppResult<(OpenVault, Vec<u8>)> {
    if password.is_empty() {
        return Err(AppError::invalid("Задайте мастер-пароль"));
    }
    create_database_with_key(name, VaultKey::new(password))
}

pub(crate) fn create_database_with_key(name: &str, key: VaultKey) -> AppResult<(OpenVault, Vec<u8>)> {
    let mut db = Database::with_config(new_database_config());
    db.meta.generator = Some("Passmanager".to_string());
    db.meta.database_name = Some(name.to_string());
    db.meta.database_name_changed = Some(Times::now());
    db.meta.recyclebin_enabled = Some(true);
    db.meta.settings_changed = Some(Times::now());
    db.root_mut().name = "Root".to_string();

    let data = serialize_verified(&db, key.database_key())?;
    Ok((
        OpenVault {
            db,
            key,
            source_hash: sha256_hex(&data),
        },
        data,
    ))
}

impl CredentialChange {
    pub(crate) fn prepare(
        mut self,
        current: VaultKey,
        replacement: VaultKey,
        allow_upgrade: bool,
    ) -> AppResult<PreparedCredentialChange> {
        prepare_in_place(&mut self.open.db, allow_upgrade)?;
        let data = fs::read(&self.path)?;
        if sha256_hex(&data) != self.open.source_hash {
            return Err(AppError::new("external_change", "Файл изменился. Откройте базу заново."));
        }
        Database::parse(&data, current.database_key())?;
        if Database::parse(&data, replacement.database_key()).is_ok() {
            return Err(AppError::new("credentials_unchanged", "Задайте новый мастер-пароль или файл ключа."));
        }
        self.open.db.meta.master_key_changed = Some(Times::now());
        let data = serialize_verified(&self.open.db, replacement.database_key())?;
        let source_hash = std::mem::replace(&mut self.open.source_hash, sha256_hex(&data));
        self.open.key = replacement;
        Ok(PreparedCredentialChange {
            generation: self.generation,
            source_hash,
            open: self.open,
            data,
        })
    }
}

fn prepare_in_place(db: &mut Database, allow_upgrade: bool) -> AppResult<()> {
    let target = target_minor();
    match db.config.version {
        DatabaseVersion::KDB4(minor) if minor == target => Ok(()),
        DatabaseVersion::KDB4(minor) if minor < target && allow_upgrade => db
            .upgrade()
            .map_err(|error| AppError::new("save_failed", format!("Не удалось обновить формат базы: {error}"))),
        DatabaseVersion::KDB4(minor) if minor < target => Err(AppError::new(
            "upgrade_required",
            "База в формате KDBX 4.0. Чтобы сохранить изменения, её нужно обновить до KDBX 4.1.",
        )),
        _ => Err(AppError::new(
            "read_only",
            "База в формате KDBX 3.x — сохранение не поддерживается. Используйте «Сохранить как…», чтобы создать копию в формате KDBX 4.1.",
        )),
    }
}

pub(crate) fn serialize_verified(db: &Database, key: DatabaseKey) -> AppResult<Vec<u8>> {
    let error = || AppError::new("save_verification_failed", "Не удалось проверить сохранённую базу.");
    let mut data = Vec::new();
    db.save(&mut data, key.clone())?;
    let reopened = Database::parse(&data, key).map_err(|_| error())?;
    if reopened.config.version != db.config.version
        || reopened.root().id() != db.root().id()
        || reopened.num_groups() != db.num_groups()
        || reopened.num_entries() != db.num_entries()
        || reopened.num_attachments() != db.num_attachments()
    {
        return Err(error());
    }
    Ok(data)
}

/// Код по секрету или otpauth://-ссылке, введённым вручную (без записи в базу).
pub fn totp_code_from_secret(secret: &str) -> AppResult<TotpCode> {
    let uri = normalize_totp(secret, "TOTP")?;
    totp_code_from_uri(&uri)
}

fn totp_code_from_uri(uri: &str) -> AppResult<TotpCode> {
    let totp = parse_totp(uri).ok_or_else(|| AppError::new("totp_invalid", "Некорректные данные TOTP"))?;
    let code = totp
        .value_now()
        .map_err(|e| AppError::internal(format!("Ошибка системного времени: {e}")))?;

    Ok(TotpCode {
        code: code.code,
        remaining: code.valid_for.as_secs(),
        period: code.period.as_secs(),
    })
}

/// Читает версию формата из заголовка файла — без пароля.
fn stale() -> AppError {
    AppError::new("stale", "Состояние базы изменилось. Повторите операцию.")
}

pub fn read_format(path: &Path) -> AppResult<DatabaseVersion> {
    let mut file = File::open(path)?;
    Ok(Database::get_version(&mut file)?)
}

/// Расшифровывает базу. Тяжёлая операция (KDF), поэтому вызывается вне блокировки.
pub fn open_file(path: &Path, password: &str) -> AppResult<OpenVault> {
    open_file_with_key(path, VaultKey::new(password))
}

pub(crate) fn open_file_with_key(path: &Path, key: VaultKey) -> AppResult<OpenVault> {
    open_bytes(&fs::read(path)?, key)
}

pub(crate) fn open_bytes(data: &[u8], key: VaultKey) -> AppResult<OpenVault> {
    let db = Database::parse(data, key.database_key())?;
    Ok(OpenVault {
        db,
        key,
        source_hash: sha256_hex(data),
    })
}

pub(crate) fn target_minor() -> u16 {
    match CURRENT_TARGET_DATABASE_VERSION {
        DatabaseVersion::KDB4(minor) => minor,
        _ => 1,
    }
}

fn parse_entry_id(value: &str) -> AppResult<EntryId> {
    Uuid::parse_str(value)
        .map(EntryId::from)
        .map_err(|_| AppError::invalid("Некорректный идентификатор записи"))
}

fn parse_group_id(value: &str) -> AppResult<GroupId> {
    Uuid::parse_str(value)
        .map(GroupId::from)
        .map_err(|_| AppError::invalid("Некорректный идентификатор группы"))
}

fn text(value: Option<&str>) -> String {
    value.unwrap_or_default().to_string()
}

fn ts(value: Option<NaiveDateTime>) -> Option<i64> {
    value.map(|dt| dt.and_utc().timestamp())
}

fn is_expired(times: &Times) -> bool {
    times.expires == Some(true) && times.expiry < Times::now()
}

fn expiry_matches(times: &Times, filter: ExpiryFilter, now: NaiveDateTime) -> bool {
    let expires = times.expires == Some(true);
    match filter {
        ExpiryFilter::Expired => expires && times.expiry < now,
        ExpiryFilter::Soon => expires && times.expiry >= now && times.expiry <= now + Duration::days(30),
        ExpiryFilter::Valid => expires && times.expiry >= now,
        ExpiryFilter::None => !expires,
    }
}

fn is_reserved_field(key: &str) -> bool {
    STANDARD_FIELDS.contains(&key) || key == fields::OTP || key == LEGACY_TOTP_SEED || key == LEGACY_TOTP_SETTINGS
}

/// Похоже ли значение на секрет TOTP: otpauth://-ссылка или Base32 нужной длины.
fn looks_like_totp(value: &str) -> bool {
    let trimmed = value.trim();
    if trimmed.to_ascii_lowercase().starts_with("otpauth://") {
        return true;
    }
    let secret: String = trimmed.chars().filter(|c| !c.is_whitespace() && *c != '-').collect();
    secret.len() >= 16
        && secret
            .chars()
            .all(|c| c.is_ascii_alphabetic() || ('2'..='7').contains(&c))
}

/// Поле "TOTP"/"totp" считается источником кода, только если в нём секрет или ссылка;
/// иначе это обычное пользовательское поле.
fn is_totp_source_field(key: &str, value: &str) -> bool {
    if key == fields::OTP || key == "OTP" || key == LEGACY_TOTP_SEED || key == LEGACY_TOTP_SETTINGS {
        return true;
    }
    (key == "TOTP" || key == "totp") && looks_like_totp(value)
}

fn recycle_bin_id(db: &Database) -> Option<GroupId> {
    db.meta
        .recyclebin_uuid
        .map(GroupId::from)
        .filter(|id| db.group(*id).is_some())
}

/// Создаёт корзину, если она включена в настройках базы, но ещё отсутствует.
fn ensure_recycle_bin(db: &mut Database) -> Option<GroupId> {
    if db.meta.recyclebin_enabled != Some(true) {
        return None;
    }
    if let Some(id) = recycle_bin_id(db) {
        return Some(id);
    }

    let id = db
        .root_mut()
        .add_group()
        .edit(|g| {
            g.name = RECYCLE_BIN_NAME.to_string();
        })
        .id();
    db.meta.recyclebin_uuid = Some(id.uuid());
    db.meta.recyclebin_changed = Some(Times::now());
    Some(id)
}

fn check_destination(db: &Database, group: GroupId) -> AppResult<()> {
    if db.group(group).is_none() {
        return Err(AppError::not_found("группа"));
    }
    if in_recycle_bin(db, group, recycle_bin_id(db)) {
        return Err(AppError::invalid("Выберите группу вне корзины"));
    }
    Ok(())
}

fn active_entry(db: &Database, id: EntryId) -> AppResult<EntryRef<'_>> {
    let entry = db.entry(id).ok_or_else(|| AppError::not_found("запись"))?;
    if in_recycle_bin(db, entry.parent().id(), recycle_bin_id(db)) {
        return Err(AppError::invalid("Запись находится в корзине"));
    }
    Ok(entry)
}

fn in_recycle_bin(db: &Database, group: GroupId, bin: Option<GroupId>) -> bool {
    let Some(bin) = bin else { return false };
    let mut current = Some(group);
    while let Some(id) = current {
        if id == bin {
            return true;
        }
        current = db.group(id).and_then(|g| g.parent().map(|parent| parent.id()));
    }
    false
}

/// Путь до группы от корня, без имени корневой группы.
/// Количество записей без учёта корзины.
fn visible_entry_count(db: &Database) -> usize {
    let bin = recycle_bin_id(db);
    if bin.is_none() {
        return db.num_entries();
    }
    db.iter_all_entries()
        .filter(|entry| !in_recycle_bin(db, entry.parent().id(), bin))
        .count()
}

fn group_path(db: &Database, group: GroupId) -> Vec<String> {
    let mut path = Vec::new();
    let mut current = db.group(group).map(|g| g.id());
    while let Some(id) = current {
        let Some(g) = db.group(id) else { break };
        let Some(parent) = g.parent() else { break };
        path.push(g.name.clone());
        current = Some(parent.id());
    }
    path.reverse();
    path
}

fn walk_group(group: GroupRef<'_>, path: Vec<String>, bin: Option<GroupId>, out: &mut Vec<EntrySummary>) -> GroupDto {
    let id = group.id();
    let mut entry_count = 0usize;

    for entry in group.entries() {
        out.push(entry_summary(&entry, path.clone()));
        entry_count += 1;
    }

    let mut children = Vec::new();
    for child in group.groups() {
        let mut child_path = path.clone();
        child_path.push(child.name.clone());
        let dto = walk_group(child, child_path, bin, out);
        entry_count += dto.entry_count;
        children.push(dto);
    }

    GroupDto {
        id: id.uuid().to_string(),
        name: group.name.clone(),
        notes: group.notes.clone(),
        is_recycle_bin: bin == Some(id),
        entry_count,
        children,
    }
}

fn entry_summary(entry: &EntryRef<'_>, path: Vec<String>) -> EntrySummary {
    let kind = resolved_kind(entry);
    let access_count = (kind == "server").then(|| access_ids(entry).len());
    EntrySummary {
        id: entry.id().uuid().to_string(),
        kind: Some(kind),
        access_count,
        group_id: entry.parent().id().uuid().to_string(),
        group_path: path,
        title: text(entry.get_title()),
        username: text(entry.get_username()),
        url: text(entry.get_url()),
        tags: entry.tags.clone(),
        has_totp: totp_uri(entry).is_some()
            || (access_count.is_some()
                && entry
                    .fields
                    .iter()
                    .any(|(key, value)| is_access_totp_key(key) && !value.get().trim().is_empty())),
        has_password: entry.get_password().is_some_and(|value| !value.is_empty()),
        attachment_count: entry.attachments_named().count(),
        modified: ts(entry.times.last_modification),
        expired: is_expired(&entry.times),
        favorite: entry_favorite(entry),
    }
}

fn entry_detail(db: &Database, id: EntryId) -> AppResult<EntryDetail> {
    let entry = db.entry(id).ok_or_else(|| AppError::not_found("запись"))?;
    let group_id = entry.parent().id();
    let bin = recycle_bin_id(db);

    let attachments = entry
        .attachments_named()
        .map(|(name, attachment)| AttachmentInfo {
            name: name.to_string(),
            size: attachment.get().len() as u64,
        })
        .collect();

    let history = entry
        .history
        .as_ref()
        .map(|h| {
            h.get_entries()
                .iter()
                .enumerate()
                .map(|(index, version)| HistoryItem {
                    index,
                    modified: ts(version.times.last_modification),
                    title: text(version.get_title()),
                })
                .collect()
        })
        .unwrap_or_default();

    Ok(EntryDetail {
        id: id.uuid().to_string(),
        kind: Some(resolved_kind(&entry)),
        group_id: group_id.uuid().to_string(),
        group_path: group_path(db, group_id),
        in_recycle_bin: in_recycle_bin(db, group_id, bin),
        title: text(entry.get_title()),
        username: text(entry.get_username()),
        password: text(entry.get_password()),
        url: text(entry.get_url()),
        url_aliases: entry_url_aliases(&entry)
            .into_iter()
            .filter(|url| https_alias_origin(url).is_some())
            .collect(),
        notes: text(entry.get(fields::NOTES)),
        totp: totp_uri(&entry),
        tags: entry.tags.clone(),
        custom_fields: custom_fields(&entry),
        attachments,
        created: ts(entry.times.creation),
        modified: ts(entry.times.last_modification),
        expires_at: if entry.times.expires == Some(true) {
            ts(Some(entry.times.expiry))
        } else {
            None
        },
        expired: is_expired(&entry.times),
        favorite: entry_favorite(&entry),
        history,
    })
}

fn custom_fields(entry: &Entry) -> Vec<CustomField> {
    let mut fields: Vec<CustomField> = entry
        .fields
        .iter()
        .filter(|(key, value)| !is_reserved_field(key) && !is_totp_source_field(key, value.get()))
        .map(|(key, value)| CustomField {
            key: key.clone(),
            value: value.get().clone(),
            protected: value.is_protected() || is_protected_custom_field(key),
        })
        .collect();
    fields.sort_by(|a, b| a.key.to_lowercase().cmp(&b.key.to_lowercase()));
    fields
}

/// Возвращает otpauth://-ссылку записи. Понимает:
///
/// - поле "otp" (и "OTP") — ссылку или голый секрет Base32;
/// - поля "TOTP"/"totp", если в них секрет или ссылка;
/// - legacy-поля KeePassXC "TOTP Seed" + "TOTP Settings".
fn totp_uri(entry: &Entry) -> Option<String> {
    let title = entry.get_title().unwrap_or("Entry");

    for key in [fields::OTP, "OTP"] {
        let value = entry.get(key).map(str::trim).filter(|value| !value.is_empty());
        if let Some(value) = value {
            // Голый секрет приводим к ссылке; непонятное значение отдаём как есть,
            // чтобы в карточке появилась понятная ошибка.
            return Some(normalize_totp(value, title).unwrap_or_else(|_| value.to_string()));
        }
    }

    for key in ["TOTP", "totp"] {
        let value = entry.get(key).map(str::trim).filter(|value| looks_like_totp(value));
        if let Some(value) = value {
            return Some(normalize_totp(value, title).unwrap_or_else(|_| value.to_string()));
        }
    }

    let seed = entry.get(LEGACY_TOTP_SEED)?.trim();
    if seed.is_empty() {
        return None;
    }

    let settings = entry.get(LEGACY_TOTP_SETTINGS).unwrap_or_default();
    let mut parts = settings.split(';');
    let period = parts.next().and_then(|s| s.trim().parse::<u32>().ok()).unwrap_or(30);
    let digits = parts.next().and_then(|s| s.trim().parse::<u32>().ok()).unwrap_or(6);

    Some(format!(
        "otpauth://totp/{}?secret={}&period={}&digits={}",
        percent_encode(title),
        seed,
        period,
        digits
    ))
}

fn is_field_number(number: &str) -> bool {
    !number.is_empty() && !number.starts_with('0') && number.bytes().all(|digit| digit.is_ascii_digit())
}

/// Номера полей совпадают с readDevice, включая разрывы в нумерации.
fn access_field_id(key: &str) -> Option<&str> {
    if is_access_totp_key(key) {
        let number = key.split('.').nth(2)?;
        return is_field_number(number).then_some(number);
    }
    let (number, name) = key.strip_prefix("Passmanager.Access.")?.split_once('.')?;
    (is_field_number(number)
        && matches!(
            name,
            "Username"
                | "Password"
                | "Protocol"
                | "Port"
                | "PrivateKey"
                | "Passphrase"
                | "Address"
                | "Role"
                | "Environment"
                | "RotateAt"
        ))
    .then_some(number)
}

fn access_ids(entry: &Entry) -> Vec<&str> {
    let mut ids: Vec<_> = entry.fields.keys().filter_map(|key| access_field_id(key)).collect();
    ids.push("1");
    // Сортируем как десятичные числа без потери точности или ограничения разрядности.
    ids.sort_unstable_by(|a, b| a.len().cmp(&b.len()).then_with(|| a.cmp(b)));
    ids.dedup();
    ids
}

/// Первый доступ хранит логин и пароль в стандартных полях KeePass.
fn account_field<'a>(entry: &'a Entry, access_id: Option<&str>, key: &str) -> Option<&'a str> {
    match access_id {
        None | Some("1") => entry.get(key),
        Some(id) => {
            let name = if key == fields::USERNAME { "Username" } else { key };
            entry.get(&format!("Passmanager.Access.{id}.{name}"))
        }
    }
}

fn access_totp<'a>(entry: &'a Entry, id: &str) -> Option<&'a str> {
    let key = format!("Passmanager.Access.{id}.Totp");
    entry
        .get(&key)
        .or_else(|| {
            entry
                .fields
                .iter()
                .find(|(name, _)| name.eq_ignore_ascii_case(&key))
                .map(|(_, value)| value.get().as_str())
        })
        .map(str::trim)
        .filter(|value| !value.is_empty())
}

fn entry_totp_uri(entry: &Entry, access_id: Option<&str>) -> AppResult<String> {
    if let Some(id) = access_id {
        if !is_field_number(id) {
            return Err(AppError::invalid("Некорректный идентификатор доступа"));
        }
        let raw = access_totp(entry, id).ok_or_else(|| AppError::new("no_totp", "У доступа нет TOTP"))?;
        normalize_totp(raw, entry.get_title().unwrap_or("TOTP"))
    } else {
        totp_uri(entry).ok_or_else(|| AppError::new("no_totp", "У записи нет TOTP"))
    }
}

fn is_extra_address(key: &str) -> bool {
    key.strip_prefix("Passmanager.Address.").is_some_and(is_field_number)
}

fn searchable_field(key: &str, value: &Value<String>) -> bool {
    if value.is_protected() || is_protected_custom_field(key) || is_totp_source_field(key, value.get()) {
        return false;
    }
    // Названия распространённых секретных полей в импортированных KDBX.
    let name: String = key
        .rsplit('.')
        .next()
        .unwrap_or(key)
        .chars()
        .filter(|ch| ch.is_ascii_alphanumeric())
        .map(|ch| ch.to_ascii_lowercase())
        .collect();
    if matches!(
        name.as_str(),
        "password"
            | "passphrase"
            | "privatekey"
            | "sshprivatekey"
            | "secretkey"
            | "apikey"
            | "secret"
            | "clientsecret"
            | "token"
            | "authtoken"
            | "accesstoken"
            | "refreshtoken"
            | "bearertoken"
            | "seedphrase"
            | "mnemonic"
            | "pin"
            | "cvv"
            | "cvc"
            | "cardnumber"
            | "otp"
            | "totp"
            | "otpsecret"
            | "totpseed"
            | "totpsettings"
            | "totpsecret"
            | "recoverycode"
            | "recoverycodes"
            | "recoverykey"
            | "securitycode"
    ) {
        return false;
    }

    let raw = value.get().trim();
    !raw.to_ascii_lowercase().starts_with("otpauth://")
        && !(raw.starts_with("-----BEGIN ") && raw.contains("PRIVATE KEY-----"))
        && !raw.starts_with("PuTTY-User-Key-File-")
}

fn searchable_text<'a>(entry: &'a Entry, key: &str) -> Option<&'a str> {
    entry
        .fields
        .get(key)
        .filter(|value| searchable_field(key, value))
        .map(|value| value.get().as_str())
}

fn access_summary(entry: &Entry, id: &str, protected_addresses: &[&str]) -> SearchAccess {
    let key = |name| format!("Passmanager.Access.{id}.{name}");
    let get = |name| searchable_text(entry, &key(name)).unwrap_or_default();
    let protocol_key = key("Protocol");
    let protocol = match entry.fields.get(&protocol_key) {
        None => "SSH",
        Some(value) if !searchable_field(&protocol_key, value) => "",
        Some(value) if value.get().is_empty() => "SSH",
        Some(value) => value.get().as_str(),
    };
    let port_key = key("Port");
    let port = if entry.fields.contains_key(&port_key) {
        get("Port")
    } else {
        match protocol {
            "SSH" => "22",
            "HTTPS" => "443",
            "RDP" => "3389",
            "WinBox" => "8291",
            "HTTP" => "80",
            "VNC" => "5900",
            _ => "",
        }
    };
    let username = if id == "1" {
        searchable_text(entry, fields::USERNAME).unwrap_or_default()
    } else {
        get("Username")
    };
    let address_key = key("Address");
    let primary_address = searchable_text(entry, fields::URL).unwrap_or_default();
    let address = match entry.fields.get(&address_key) {
        None => primary_address,
        Some(value) if !searchable_field(&address_key, value) => "",
        Some(value) if value.get().is_empty() => primary_address,
        Some(value) => value.get().as_str(),
    };
    SearchAccess {
        id: id.into(),
        username: username.into(),
        protocol: protocol.into(),
        port: port.into(),
        address: if protected_addresses.contains(&address) {
            String::new()
        } else {
            address.into()
        },
        role: get("Role").into(),
        environment: get("Environment").into(),
        has_password: account_field(entry, Some(id), fields::PASSWORD).is_some_and(|value| !value.is_empty()),
        has_totp: access_totp(entry, id).is_some(),
    }
}

fn same_access_identity(a: &SearchAccess, b: &SearchAccess) -> bool {
    a.username == b.username
        && a.protocol == b.protocol
        && a.port == b.port
        && a.address == b.address
        && a.role == b.role
        && a.environment == b.environment
}

fn protected_addresses(entry: &Entry) -> Vec<&str> {
    entry
        .fields
        .iter()
        .filter(|(key, value)| (is_extra_address(key) || key.as_str() == fields::URL) && !searchable_field(key, value))
        .map(|(_, value)| value.get().as_str())
        .collect()
}

fn contains_query(value: &str, needle: &str) -> bool {
    value.to_lowercase().contains(needle)
}

fn entry_matches(entry: &Entry, needle: &str) -> bool {
    let kind = resolved_kind(entry);
    [fields::TITLE, fields::USERNAME, fields::URL, fields::NOTES]
        .into_iter()
        .filter(|key| kind != "server" || *key != fields::USERNAME)
        .filter_map(|key| searchable_text(entry, key))
        .chain(entry.tags.iter().map(String::as_str))
        .any(|value| contains_query(value, needle))
        || (kind == "login"
            && entry_url_aliases(entry)
                .iter()
                .any(|url| contains_query(url, needle) && https_alias_origin(url).is_some()))
        || entry.fields.iter().any(|(key, value)| {
            !is_reserved_field(key)
                && !key.to_ascii_lowercase().starts_with("passmanager.access.")
                && !key.to_ascii_lowercase().starts_with("passmanager.address.")
                && searchable_field(key, value)
                && (contains_query(key, needle) || contains_query(value.get(), needle))
        })
}

fn search_access_matches(entry: &Entry, kind: &str, needle: &str, protocol: Option<&str>) -> Vec<Option<SearchAccess>> {
    let mut general_match = needle.is_empty() || entry_matches(entry, needle);
    if kind != "server" {
        return if protocol.is_none() && general_match {
            vec![None]
        } else {
            vec![]
        };
    }

    let protected_addresses = protected_addresses(entry);
    let accesses: Vec<_> = access_ids(entry)
        .into_iter()
        .map(|id| access_summary(entry, id, &protected_addresses))
        .collect();

    general_match |= entry.fields.iter().any(|(key, value)| {
        is_extra_address(key)
            && searchable_field(key, value)
            && !protected_addresses.contains(&value.get().as_str())
            && !accesses.iter().any(|access| access.address == *value.get())
            && contains_query(value.get(), needle)
    });

    let matched: Vec<_> = accesses
        .into_iter()
        .filter(|access| {
            let account_match = !needle.is_empty()
                && ([
                    &access.username,
                    &access.protocol,
                    &access.port,
                    &access.role,
                    &access.environment,
                ]
                .into_iter()
                .any(|value| contains_query(value, needle))
                    || searchable_text(entry, &format!("Passmanager.Access.{}.Address", access.id))
                        .is_some_and(|address| !address.is_empty() && contains_query(&access.address, needle)));
            match protocol {
                Some(protocol) => {
                    !access.protocol.is_empty()
                        && access.protocol.to_lowercase() == protocol.to_lowercase()
                        && (general_match || account_match)
                }
                None => account_match,
            }
        })
        .map(Some)
        .collect();

    if matched.is_empty() && protocol.is_none() && general_match {
        vec![None]
    } else {
        matched
    }
}

/// Приводит ввод пользователя к otpauth://-ссылке и проверяет её.
fn normalize_totp(input: &str, title: &str) -> AppResult<String> {
    let raw = input.trim();
    let uri = if raw.to_ascii_lowercase().starts_with("otpauth://") {
        raw.to_string()
    } else {
        let mut secret: String = raw
            .chars()
            .filter(|c| !c.is_whitespace() && *c != '-')
            .collect::<String>()
            .to_ascii_uppercase();
        if secret.is_empty()
            || !secret
                .chars()
                .all(|c| c.is_ascii_uppercase() || ('2'..='7').contains(&c))
        {
            return Err(AppError::invalid(
                "Секрет TOTP должен быть в формате Base32 (A–Z, 2–7) или otpauth://-ссылкой",
            ));
        }
        while secret.len() % 8 != 0 {
            secret.push('=');
        }
        format!(
            "otpauth://totp/{}?secret={}&digits=6&period=30",
            percent_encode(title),
            secret
        )
    };

    parse_totp(&uri).ok_or_else(|| AppError::invalid("Некорректные данные TOTP"))?;
    Ok(uri)
}

fn parse_totp(uri: &str) -> Option<TOTP> {
    let totp: TOTP = uri.parse().ok()?;
    if totp.period == 0 || !(1..=19).contains(&totp.digits) {
        return None;
    }
    let url = reqwest::Url::parse(uri).ok()?;
    let seed = url.query_pairs().filter(|(name, _)| name == "secret").last()?.1;
    if seed.trim_end_matches('=').is_empty() {
        return None;
    }
    Some(totp)
}

fn percent_encode(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for byte in input.as_bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.' | b'~') {
            out.push(*byte as char);
        } else {
            out.push_str(&format!("%{byte:02X}"));
        }
    }
    out
}

fn set_text(entry: &mut EntryMut<'_>, key: &str, value: &str) {
    if value.is_empty() {
        entry.fields.remove(key);
    } else if entry.fields.get(key).is_some_and(|field| field.is_protected()) {
        entry.set_protected(key, value);
    } else {
        entry.set_unprotected(key, value);
    }
}

/// Записывает значения из формы в запись. При обновлении вызывается внутри
/// edit_tracking, поэтому предыдущая версия попадает в историю.
#[cfg(test)]
fn apply_entry(entry: &mut EntryMut<'_>, input: &EntryInput) -> AppResult<()> {
    apply_validated(entry, input, validate_entry_input(input)?);
    Ok(())
}

struct ValidatedInput {
    otp: Option<String>,
    expiry: Option<Option<NaiveDateTime>>,
    url_aliases_data: Option<String>,
}

fn validate_url_aliases(input: &EntryInput) -> AppResult<Option<String>> {
    let Some(aliases) = input.url_aliases.as_ref().filter(|aliases| !aliases.is_empty()) else {
        return Ok(None);
    };
    if input.kind.as_deref().map(str::trim) != Some("login") {
        return Err(AppError::invalid("Дополнительные сайты доступны только для записей типа «Логин»"));
    }
    let mut origins: HashSet<_> = browser_access::https_origin(&input.url).into_iter().collect();
    let mut urls = Vec::with_capacity(aliases.len());
    for alias in aliases {
        let url = alias.trim();
        let origin = https_alias_origin(url)
            .ok_or_else(|| AppError::invalid("Введите полный HTTPS-адрес без логина, пароля и шаблонов"))?;
        if !origins.insert(origin) {
            return Err(AppError::invalid("Каждый сайт должен иметь свой домен или порт"));
        }
        urls.push(url);
    }
    serde_json::to_string(&urls)
        .map(Some)
        .map_err(|_| AppError::internal("Не удалось сохранить дополнительные сайты"))
}

fn validate_entry_input(input: &EntryInput) -> AppResult<ValidatedInput> {
    // Проверяем до edit_tracking, чтобы не потерять значение при записи в один ключ.
    let mut keys = HashSet::new();
    for field in &input.custom_fields {
        let key = field.key.trim();
        if key.is_empty() || is_reserved_field(key) || is_totp_source_field(key, &field.value) {
            return Err(AppError::invalid("Укажите другое имя дополнительного поля"));
        }
        if !keys.insert(key) {
            return Err(AppError::invalid("Имена дополнительных полей должны быть уникальными"));
        }
        if is_access_totp_key(key) && !field.value.trim().is_empty() {
            normalize_totp(&field.value, &input.title)?;
        }
    }
    let otp = input
        .totp
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|raw| normalize_totp(raw, &input.title))
        .transpose()?;
    let expiry = input
        .expires_at
        .map(|value| {
            value
                .map(|seconds| {
                    DateTime::from_timestamp(seconds, 0)
                        .filter(|date| (1..=9999).contains(&date.year()))
                        .map(|date| date.naive_utc())
                        .ok_or_else(|| AppError::invalid("Некорректный срок действия записи"))
                })
                .transpose()
        })
        .transpose()?;
    let url_aliases_data = validate_url_aliases(input)?;
    Ok(ValidatedInput {
        otp,
        expiry,
        url_aliases_data,
    })
}

fn apply_validated(entry: &mut EntryMut<'_>, input: &EntryInput, validated: ValidatedInput) {
    set_text(entry, fields::TITLE, &input.title);
    set_text(entry, fields::USERNAME, &input.username);
    set_text(entry, fields::URL, &input.url);
    set_text(entry, fields::NOTES, &input.notes);
    if input.url_aliases.is_some() {
        match validated.url_aliases_data {
            Some(data) if Some(data.as_str()) != entry_url_aliases_data(entry) => {
                entry.custom_data.insert(
                    URL_ALIASES_CUSTOM_DATA_KEY.into(),
                    CustomDataItem {
                        value: Some(CustomDataValue::String(data)),
                        last_modification_time: Some(Times::now()),
                    },
                );
            }
            None => {
                entry.custom_data.remove(URL_ALIASES_CUSTOM_DATA_KEY);
            }
            Some(_) => (),
        }
    }

    if input.password.is_empty() {
        entry.fields.remove(fields::PASSWORD);
    } else {
        entry.set_protected(fields::PASSWORD, input.password.as_str());
    }

    // Все возможные источники TOTP заменяются одним каноническим полем "otp".
    let old_totp_keys: Vec<String> = entry
        .fields
        .iter()
        .filter(|(key, value)| is_totp_source_field(key, value.get()))
        .map(|(key, _)| key.clone())
        .collect();
    for key in old_totp_keys {
        entry.fields.remove(&key);
    }
    if let Some(uri) = validated.otp {
        entry.set_protected(fields::OTP, uri);
    }

    let old_custom: Vec<String> = entry
        .fields
        .keys()
        .filter(|key| !is_reserved_field(key))
        .cloned()
        .collect();
    for key in old_custom {
        entry.fields.remove(&key);
    }
    for field in &input.custom_fields {
        let key = field.key.trim();
        if field.protected || is_protected_custom_field(key) {
            entry.set_protected(key, field.value.as_str());
        } else {
            entry.set_unprotected(key, field.value.as_str());
        }
    }

    let mut tags: Vec<String> = Vec::new();
    for tag in &input.tags {
        let tag = tag.trim();
        if !tag.is_empty() && !tags.iter().any(|t| t.eq_ignore_ascii_case(tag)) {
            tags.push(tag.to_string());
        }
    }
    entry.tags = tags;

    set_entry_kind(entry, input.kind.as_deref());

    if let Some(expiry) = validated.expiry {
        entry.times.expires = Some(expiry.is_some());
        if let Some(expiry) = expiry {
            entry.times.expiry = expiry;
        }
    }

    entry.times.last_modification = Some(Times::now());
}

#[cfg(test)]
mod tests {
    use super::*;
    use keepass::db::GroupId;

    fn new_db_with_entry() -> (Database, EntryId, GroupId) {
        let mut db = Database::new();
        let group = db.root_mut().add_group().edit(|g| g.name = "Work".into()).id();
        let entry = db
            .group_mut(group)
            .unwrap()
            .add_entry()
            .edit(|e| {
                e.set_unprotected(fields::TITLE, "GitHub");
                e.set_unprotected(fields::USERNAME, "octocat");
                e.set_protected(fields::PASSWORD, "hunter2");
                e.set_unprotected(fields::URL, "https://github.com");
                e.tags.push("dev".into());
            })
            .id();
        (db, entry, group)
    }

    #[test]
    fn imported_secrets_are_hidden_even_without_kdbx_protected_flag() {
        for key in PROTECTED_CUSTOM_FIELDS {
            let (mut db, id, _) = new_db_with_entry();
            db.entry_mut(id).unwrap().set_unprotected(key, "unique_test_value");
            let entry = db.entry(id).unwrap();
            assert!(!entry_matches(&entry, "unique_test_value"));
            assert!(custom_fields(&entry).iter().any(|f| f.key == key && f.protected));
        }
    }

    #[test]
    fn protected_imported_notes_stay_out_of_search_after_editing() {
        let (mut db, id, _) = new_db_with_entry();
        let mut entry = db.entry_mut(id).unwrap();
        entry.set_protected(fields::NOTES, "private note");
        set_text(&mut entry, fields::NOTES, "updated private note");
        assert!(!entry_matches(&entry, "private note"));
        assert!(entry.fields[fields::NOTES].is_protected());
    }

    #[test]
    fn normalize_accepts_otpauth_uri() {
        let uri = normalize_totp(
            "otpauth://totp/GitHub?secret=JBSWY3DPEHPK3PXP&digits=6&period=30",
            "GitHub",
        )
        .unwrap();
        assert!(uri.starts_with("otpauth://totp/"));
    }

    #[test]
    fn normalize_accepts_bare_base32_secret() {
        let uri = normalize_totp("jbsw y3dp-ehpk3pxp", "My Site").unwrap();
        assert!(uri.contains("secret=JBSWY3DPEHPK3PXP"));
        assert!(uri.contains("otpauth://totp/My%20Site"));
    }

    #[test]
    fn normalize_rejects_garbage() {
        assert!(normalize_totp("не секрет", "x").is_err());
    }

    #[test]
    fn legacy_totp_fields_are_recognized() {
        let (mut db, entry_id, _) = new_db_with_entry();
        db.entry_mut(entry_id).unwrap().edit(|e| {
            e.set_protected(LEGACY_TOTP_SEED, "JBSWY3DPEHPK3PXP");
            e.set_unprotected(LEGACY_TOTP_SETTINGS, "30;6");
        });

        let entry = db.entry(entry_id).unwrap();
        let uri = totp_uri(&entry).expect("legacy TOTP должен распознаваться");
        assert!(uri.contains("secret=JBSWY3DPEHPK3PXP"));
        assert!(uri.contains("period=30"));
        assert!(uri.contains("digits=6"));
        assert!(
            custom_fields(&entry).is_empty(),
            "legacy-поля не показываются как пользовательские"
        );
    }

    #[test]
    fn apply_entry_replaces_custom_fields_and_keeps_protection() {
        let (mut db, entry_id, _) = new_db_with_entry();
        db.entry_mut(entry_id).unwrap().edit(|e| {
            e.set_unprotected("Region", "eu");
            e.set_protected("PIN", "1234");
        });

        let input = EntryInput {
            title: "GitHub".into(),
            username: "octocat".into(),
            password: "new-password".into(),
            url: "https://github.com".into(),
            notes: "note".into(),
            totp: Some("JBSWY3DPEHPK3PXP".into()),
            tags: vec!["dev".into(), "dev".into(), " ".into()],
            custom_fields: vec![crate::dto::CustomFieldInput {
                key: "PIN".into(),
                value: "4321".into(),
                protected: true,
            }],
            ..Default::default()
        };

        apply_entry(&mut db.entry_mut(entry_id).unwrap(), &input).unwrap();

        let entry = db.entry(entry_id).unwrap();
        assert_eq!(entry.get_password(), Some("new-password"));
        assert_eq!(entry.get("Region"), None);
        assert_eq!(entry.get("PIN"), Some("4321"));
        assert!(entry.fields.get("PIN").unwrap().is_protected());
        assert!(entry.fields.get(fields::PASSWORD).unwrap().is_protected());
        assert!(entry.fields.get(fields::OTP).unwrap().is_protected());
        assert_eq!(entry.tags, vec!["dev".to_string()]);
    }

    #[test]
    fn url_aliases_roundtrip_without_rewriting_the_primary_url() {
        let (mut db, id, _) = new_db_with_entry();
        let primary = "intranet.example.test:8443/login";
        let urls = vec![
            "https://login.example.test/account".to_string(),
            "https://login.example.test:8443/other".to_string(),
        ];
        let mut input: EntryInput = serde_json::from_value(serde_json::json!({
            "title": "Login",
            "kind": "login",
            "url": primary,
        }))
        .unwrap();
        assert!(input.url_aliases.is_none());
        apply_entry(&mut db.entry_mut(id).unwrap(), &input).unwrap();
        let legacy = entry_detail(&db, id).unwrap();
        assert_eq!(legacy.url, primary);
        assert!(legacy.url_aliases.is_empty());

        input.url_aliases = Some(urls.clone());
        apply_entry(&mut db.entry_mut(id).unwrap(), &input).unwrap();
        let key = DatabaseKey::new().with_password("test-password");
        let data = serialize_verified(&db, key.clone()).unwrap();
        let mut db = Database::parse(&data, key).unwrap();
        let reopened = entry_detail(&db, id).unwrap();
        assert_eq!(reopened.url, primary);
        assert_eq!(reopened.url_aliases, urls);
        assert!(reopened.custom_fields.is_empty());
        assert!(entry_matches(&db.entry(id).unwrap(), "login.example.test:8443"));

        input.title = "Renamed".into();
        input.url_aliases = None;
        apply_entry(&mut db.entry_mut(id).unwrap(), &input).unwrap();
        assert_eq!(entry_detail(&db, id).unwrap().url_aliases, urls);

        input.kind = Some("note".into());
        apply_entry(&mut db.entry_mut(id).unwrap(), &input).unwrap();
        assert!(!entry_matches(&db.entry(id).unwrap(), "login.example.test:8443"));

        input.url_aliases = Some(vec![]);
        apply_entry(&mut db.entry_mut(id).unwrap(), &input).unwrap();
        input.kind = Some("login".into());
        input.url_aliases = None;
        apply_entry(&mut db.entry_mut(id).unwrap(), &input).unwrap();
        assert_eq!(entry_detail(&db, id).unwrap().url, primary);
        assert!(!entry_matches(&db.entry(id).unwrap(), "login.example.test:8443"));
        assert!(
            !db.entry(id)
                .unwrap()
                .custom_data
                .contains_key(URL_ALIASES_CUSTOM_DATA_KEY)
        );
    }

    #[test]
    fn url_aliases_reject_invalid_addresses_and_duplicate_origins() {
        let mut input = EntryInput {
            kind: Some("login".into()),
            url: "https://example.test/primary".into(),
            ..Default::default()
        };
        for invalid in [
            "",
            "example.test",
            "//example.test",
            "http://example.test",
            "https:///extra.test",
            "https://user:password@extra.test",
            "https://@extra.test",
            "https://extra.test\\login",
            "https://ex\ttra.test",
            "https://*.extra.test",
            "https://%2a.extra.test",
            "https://EXAMPLE.test:443/duplicates-primary",
        ] {
            input.url_aliases = Some(vec![invalid.into()]);
            assert!(validate_entry_input(&input).is_err(), "{invalid:?}");
        }
        input.url_aliases = Some(vec![
            "https://EXTRA.test:443/path".into(),
            "https://extra.test/other".into(),
        ]);
        assert!(validate_entry_input(&input).is_err());
        input.url_aliases = Some(vec![" https://extra.test:8443/other ".into()]);
        assert_eq!(
            validate_url_aliases(&input).unwrap().as_deref(),
            Some(r#"["https://extra.test:8443/other"]"#)
        );
        input.kind = Some("server".into());
        assert!(validate_entry_input(&input).is_err());
    }

    #[test]
    fn bare_secret_in_otp_field_is_recognized() {
        let (mut db, entry_id, _) = new_db_with_entry();
        db.entry_mut(entry_id).unwrap().edit(|e| {
            e.set_protected(fields::OTP, "jbswy3dp ehpk3pxp");
        });

        let entry = db.entry(entry_id).unwrap();
        let uri = totp_uri(&entry).expect("голый секрет должен распознаваться");
        assert!(uri.starts_with("otpauth://totp/"));
        assert!(uri.contains("secret=JBSWY3DPEHPK3PXP"));
    }

    #[test]
    fn totp_named_field_is_a_source_only_when_it_holds_a_secret() {
        let (mut db, entry_id, _) = new_db_with_entry();
        db.entry_mut(entry_id).unwrap().edit(|e| {
            e.set_protected("TOTP", "JBSWY3DPEHPK3PXP");
            e.set_unprotected("totp", "просто заметка");
        });

        let entry = db.entry(entry_id).unwrap();
        assert!(totp_uri(&entry).expect("секрет").contains("secret=JBSWY3DPEHPK3PXP"));

        let custom = custom_fields(&entry);
        assert_eq!(custom.len(), 1, "поле без секрета остаётся пользовательским");
        assert_eq!(custom[0].key, "totp");
        assert_eq!(custom[0].value, "просто заметка");
    }

    #[test]
    fn updating_entry_replaces_all_totp_sources() {
        let (mut db, entry_id, _) = new_db_with_entry();
        db.entry_mut(entry_id).unwrap().edit(|e| {
            e.set_protected("TOTP", "JBSWY3DPEHPK3PXP");
            e.set_protected(LEGACY_TOTP_SEED, "JBSWY3DPEHPK3PXP");
            e.set_unprotected(LEGACY_TOTP_SETTINGS, "30;6");
        });

        let input = EntryInput {
            title: "GitHub".into(),
            totp: Some("JBSWY3DPEHPK3PXP".into()),
            ..Default::default()
        };
        apply_entry(&mut db.entry_mut(entry_id).unwrap(), &input).unwrap();

        let entry = db.entry(entry_id).unwrap();
        assert!(entry.get("TOTP").is_none());
        assert!(entry.get(LEGACY_TOTP_SEED).is_none());
        assert!(entry.get(LEGACY_TOTP_SETTINGS).is_none());
        assert_eq!(
            entry.get(fields::OTP),
            Some("otpauth://totp/GitHub?secret=JBSWY3DPEHPK3PXP&digits=6&period=30")
        );
    }

    #[test]
    fn manual_secret_gives_code() {
        let code = totp_code_from_secret("JBSWY3DPEHPK3PXP").expect("код");
        assert_eq!(code.code.len(), 6);
        assert_eq!(code.period, 30);
        assert!(code.remaining <= code.period);
        assert!(totp_code_from_secret("не секрет").is_err());
    }

    #[test]
    fn seed_phrase_is_always_protected_and_not_searchable() {
        let (mut db, entry_id, _) = new_db_with_entry();
        let phrase = "witch collapse practice feed shame open despair creek road again ice least";
        let input = EntryInput {
            title: "Wallet".into(),
            custom_fields: vec![crate::dto::CustomFieldInput {
                key: SEED_PHRASE_FIELD.into(),
                value: phrase.into(),
                // Даже если форма не пометила поле защищённым, бэкенд делает это сам.
                protected: false,
            }],
            ..Default::default()
        };
        apply_entry(&mut db.entry_mut(entry_id).unwrap(), &input).unwrap();

        let entry = db.entry(entry_id).unwrap();
        assert!(entry.fields.get(SEED_PHRASE_FIELD).unwrap().is_protected());

        let custom = custom_fields(&entry);
        assert_eq!(custom.len(), 1);
        assert_eq!(custom[0].key, SEED_PHRASE_FIELD);
        assert!(custom[0].protected);

        assert!(!entry_matches(&entry, "witch"), "слова seed-фразы не ищутся");
        assert!(entry_matches(&entry, "wallet"));
    }

    #[test]
    fn entry_kind_is_stored_and_card_fields_are_protected() {
        let (mut db, entry_id, _) = new_db_with_entry();
        let input = EntryInput {
            title: "Card".into(),
            kind: Some("card".into()),
            custom_fields: vec![
                crate::dto::CustomFieldInput {
                    key: "Card number".into(),
                    value: "4276 3800 0000 0000".into(),
                    protected: false,
                },
                crate::dto::CustomFieldInput {
                    key: "CVV".into(),
                    value: "123".into(),
                    protected: false,
                },
                crate::dto::CustomFieldInput {
                    key: "Expiry".into(),
                    value: "12/29".into(),
                    protected: false,
                },
            ],
            ..Default::default()
        };
        apply_entry(&mut db.entry_mut(entry_id).unwrap(), &input).unwrap();

        let entry = db.entry(entry_id).unwrap();
        assert_eq!(entry_kind(&entry).as_deref(), Some("card"));
        assert!(entry.fields.get("Card number").unwrap().is_protected());
        assert!(entry.fields.get("CVV").unwrap().is_protected());
        assert!(
            !entry.fields.get("Expiry").unwrap().is_protected(),
            "срок действия не секрет"
        );

        let custom = custom_fields(&entry);
        assert_eq!(custom.len(), 3);
        assert!(custom.iter().filter(|field| field.protected).count() == 2);

        assert!(!entry_matches(&entry, "4276"), "номер карты не ищется");
        assert!(!entry_matches(&entry, "123"), "CVV не ищется");

        // Пустой тип убирает запись из пользовательских данных.
        let cleared = EntryInput {
            title: "Card".into(),
            kind: None,
            ..Default::default()
        };
        apply_entry(&mut db.entry_mut(entry_id).unwrap(), &cleared).unwrap();
        assert!(entry_kind(&db.entry(entry_id).unwrap()).is_none());
    }

    #[test]
    fn search_matches_fields_but_not_password() {
        let (db, entry_id, _) = new_db_with_entry();
        let entry = db.entry(entry_id).unwrap();
        assert!(entry_matches(&entry, "github"));
        assert!(entry_matches(&entry, "octocat"));
        assert!(entry_matches(&entry, "dev"));
        assert!(!entry_matches(&entry, "hunter2"));
        let _ = entry_id;
    }

    #[test]
    fn recycle_bin_is_created_when_enabled() {
        let mut db = Database::new();
        db.meta.recyclebin_enabled = Some(true);
        assert!(recycle_bin_id(&db).is_none());
        let bin = ensure_recycle_bin(&mut db).expect("корзина должна быть создана");
        assert_eq!(recycle_bin_id(&db), Some(bin));
        assert_eq!(
            ensure_recycle_bin(&mut db),
            Some(bin),
            "повторный вызов не создаёт вторую корзину"
        );
    }

    #[test]
    fn group_path_skips_root() {
        let (db, entry_id, group_id) = new_db_with_entry();
        let entry = db.entry(entry_id).unwrap();
        assert_eq!(group_path(&db, entry.parent().id()), vec!["Work".to_string()]);
        assert!(group_path(&db, db.root().id()).is_empty());
        let _ = group_id;
    }
}
