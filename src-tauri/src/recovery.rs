//! Encrypted recovery data lives in the app configuration, separate from the user's KDBX.

use std::fs::{self, File};
use std::io::{BufWriter, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use keepass::DatabaseVersion;
use keepass::db::{Database, EntryId, fields};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::error::{AppError, AppResult};
use crate::vault::{OpenVault, VaultKey};

const MAGIC: &[u8] = b"PMDR\x01";
const HEADER_BYTES: usize = MAGIC.len() + 16 + 64;
const MAX_RECOVERY_BYTES: usize = 256 * 1024 * 1024;
pub(crate) const MAX_EDITOR_BYTES: usize = 2 * 1024 * 1024;
const METADATA_FIELD: &str = "Passmanager.Recovery.v1";
const DISCARD_PREFIX: &str = ".discard-";
const COMMITTED: &str = "committed";

pub(crate) fn recovery_error() -> AppError {
    AppError::new(
        "recovery_failed",
        "Не удалось прочитать или записать зашифрованный черновик.",
    )
}

/// The envelope only locates the protected record and allows a locked vault to
/// check its source file. The protected record authenticates all usable metadata.
#[derive(Clone)]
pub struct Draft {
    bytes: Arc<[u8]>,
    row: EntryId,
    id: String,
    pub(crate) source_hash: String,
}

#[derive(Deserialize, Serialize)]
struct Metadata {
    id: String,
    source_hash: String,
    saved_hash: Option<String>,
    major: u16,
    minor: u16,
    dirty: bool,
}

struct BoundedBytes(Vec<u8>);

impl Write for BoundedBytes {
    fn write(&mut self, data: &[u8]) -> std::io::Result<usize> {
        if data.len() > MAX_RECOVERY_BYTES - self.0.len() {
            return Err(std::io::Error::other("recovery file exceeds size limit"));
        }
        self.0.write(data)
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

impl Draft {
    pub(crate) fn seal(
        id: &str,
        open: &OpenVault,
        dirty: bool,
        editor: Option<&str>,
        saved_hash: Option<&str>,
    ) -> AppResult<Self> {
        let mut db = open.db.clone();
        let (major, minor) = match db.config.version {
            DatabaseVersion::KDB3(minor) => (3, minor),
            DatabaseVersion::KDB4(minor) => (4, minor),
            _ => return Err(recovery_error()),
        };
        crate::sync::engine::prepare_for_save(&mut db)?;
        let metadata = Metadata {
            id: id.into(),
            source_hash: open.source_hash.clone(),
            saved_hash: saved_hash.map(str::to_owned),
            major,
            minor,
            dirty,
        };
        let row = {
            let mut root = db.root_mut();
            let mut row = root.add_entry();
            row.set_protected(
                METADATA_FIELD,
                serde_json::to_string(&metadata).map_err(|_| recovery_error())?,
            );
            if let Some(editor) = editor {
                row.set_protected(fields::PASSWORD, editor);
            }
            row.id()
        };
        let mut bytes = BufWriter::new(BoundedBytes(Vec::new()));
        bytes.write_all(MAGIC).map_err(|_| recovery_error())?;
        bytes.write_all(row.uuid().as_bytes()).map_err(|_| recovery_error())?;
        bytes
            .write_all(open.source_hash.as_bytes())
            .map_err(|_| recovery_error())?;
        db.save(&mut bytes, open.key.database_key())
            .map_err(|_| recovery_error())?;
        let bytes = bytes.into_inner().map_err(|_| recovery_error())?.0;
        Ok(Self {
            bytes: bytes.into(),
            row,
            id: id.into(),
            source_hash: open.source_hash.clone(),
        })
    }

    pub fn decrypt(&self, password: &str) -> AppResult<(OpenVault, Option<String>, bool)> {
        self.decrypt_with_key(VaultKey::new(password))
    }

    pub(crate) fn decrypt_with_key(&self, key: VaultKey) -> AppResult<(OpenVault, Option<String>, bool)> {
        let mut db = Database::open(&mut &self.bytes[HEADER_BYTES..], key.database_key()).map_err(|error| {
            let error = AppError::from(error);
            if error.code == "wrong_password" {
                error
            } else {
                recovery_error()
            }
        })?;
        let row = db.entry_mut(self.row).ok_or_else(recovery_error)?;
        let metadata: Metadata =
            serde_json::from_str(row.get(METADATA_FIELD).ok_or_else(recovery_error)?).map_err(|_| recovery_error())?;
        if metadata.id != self.id || metadata.source_hash != self.source_hash {
            return Err(recovery_error());
        }
        let editor = row.get_password().map(str::to_owned);
        row.remove();
        db.config.version = match metadata.major {
            3 => DatabaseVersion::KDB3(metadata.minor),
            4 => DatabaseVersion::KDB4(metadata.minor),
            _ => return Err(recovery_error()),
        };
        // A crash after the checked replacement may leave the pre-save draft on
        // disk. Its authenticated target hash identifies that specific write.
        let committed_hash = metadata
            .saved_hash
            .filter(|hash| crate::fsutil::check_file(Path::new(&self.id), hash).is_ok());
        let dirty = metadata.dirty && committed_hash.is_none();
        Ok((
            OpenVault {
                db,
                key,
                source_hash: committed_hash.unwrap_or(metadata.source_hash),
            },
            editor,
            dirty,
        ))
    }
}

#[derive(Clone)]
pub(crate) struct RecoveryStore(PathBuf);

impl RecoveryStore {
    pub(crate) fn new(dir: PathBuf) -> Self {
        let store = Self(dir);
        if let Ok(entries) = fs::read_dir(&store.0) {
            for entry in entries.flatten() {
                let name = entry.file_name();
                if name
                    .to_str()
                    .and_then(|name| name.strip_prefix(DISCARD_PREFIX))
                    .is_some_and(|id| Uuid::parse_str(id).is_ok())
                    && entry.file_type().is_ok_and(|kind| kind.is_dir())
                {
                    let _ = store.finish_discard(&entry.path());
                }
            }
        }
        store
    }

    pub(crate) fn directory(&self) -> &Path {
        &self.0
    }

    fn path(&self, id: &str) -> PathBuf {
        self.0.join(format!("{}.draft", crate::sync::sha256_hex(id.as_bytes())))
    }

    fn rotation_path(&self, id: &str) -> PathBuf {
        self.path(id).with_extension("rotation")
    }

    pub(crate) fn has(&self, id: &str) -> bool {
        self.path(id).try_exists().unwrap_or(true) || self.rotation_path(id).try_exists().unwrap_or(true)
    }

    pub(crate) fn load(&self, id: &str) -> AppResult<Option<Draft>> {
        // A rotation can be interrupted on either side of the vault rename.
        // Prefer the newly sealed draft only if the new vault bytes are there.
        if let Some(draft) = Self::read(id, &self.rotation_path(id))?
            && crate::fsutil::check_file(Path::new(id), &draft.source_hash).is_ok()
        {
            let latest = Self::read(id, &self.path(id))
                .ok()
                .flatten()
                .filter(|latest| latest.source_hash == draft.source_hash);
            return Ok(latest.or(Some(draft)));
        }
        Self::read(id, &self.path(id))
    }

    fn read(id: &str, path: &Path) -> AppResult<Option<Draft>> {
        let metadata = match fs::symlink_metadata(path) {
            Ok(metadata) => metadata,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(_) => return Err(recovery_error()),
        };
        if !metadata.is_file() || metadata.len() > MAX_RECOVERY_BYTES as u64 {
            return Err(recovery_error());
        }
        let file = File::open(path).map_err(|_| recovery_error())?;
        let mut bytes = Vec::new();
        file.take(MAX_RECOVERY_BYTES as u64 + 1)
            .read_to_end(&mut bytes)
            .map_err(|_| recovery_error())?;
        if bytes.len() <= HEADER_BYTES || bytes.len() > MAX_RECOVERY_BYTES || !bytes.starts_with(MAGIC) {
            return Err(recovery_error());
        }
        let row =
            EntryId::from_uuid(Uuid::from_slice(&bytes[MAGIC.len()..MAGIC.len() + 16]).map_err(|_| recovery_error())?);
        let hash = &bytes[MAGIC.len() + 16..HEADER_BYTES];
        if !hash.iter().all(u8::is_ascii_hexdigit) {
            return Err(recovery_error());
        }
        let source_hash = String::from_utf8(hash.to_vec()).map_err(|_| recovery_error())?;
        Ok(Some(Draft {
            bytes: bytes.into(),
            row,
            id: id.to_owned(),
            source_hash,
        }))
    }

    pub(crate) fn write(&self, id: &str, draft: &Draft) -> AppResult<()> {
        self.write_to(&self.path(id), draft)?;
        self.cancel_rotation(id);
        Ok(())
    }

    pub(crate) fn stage_rotation(&self, id: &str, current_hash: &str, draft: &Draft) -> AppResult<()> {
        let path = self.rotation_path(id);
        // Finalize a previous committed rotation before replacing its draft.
        if Self::read(id, &path)?.is_some_and(|previous| previous.source_hash == current_hash) {
            if Self::read(id, &self.path(id)).is_ok_and(|latest| {
                latest.is_some_and(|latest| latest.source_hash == current_hash)
            }) {
                self.remove_file(&path)?;
            } else {
                fs::rename(&path, self.path(id)).map_err(|_| recovery_error())?;
                self.sync_dir();
            }
        }
        self.write_to(&path, draft)
    }

    pub(crate) fn cancel_rotation(&self, id: &str) {
        let _ = self.remove_file(&self.rotation_path(id));
    }

    pub(crate) fn complete_rotation(&self, id: &str, keep_editor: bool) {
        if keep_editor {
            if fs::rename(self.rotation_path(id), self.path(id)).is_ok() {
                self.sync_dir();
            }
        } else {
            // The new draft continues to shadow the previous one if cleanup fails.
            let _ = self.remove(id);
        }
    }

    fn write_to(&self, path: &Path, draft: &Draft) -> AppResult<()> {
        let mut dir = fs::DirBuilder::new();
        dir.recursive(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::DirBuilderExt;
            dir.mode(0o700);
        }
        dir.create(&self.0).map_err(|_| recovery_error())?;
        crate::fsutil::write_atomic(path, &draft.bytes).map_err(|_| recovery_error())?;
        self.sync_dir();
        Ok(())
    }

    pub(crate) fn remove(&self, id: &str) -> AppResult<()> {
        self.remove_file(&self.path(id))?;
        self.remove_file(&self.rotation_path(id))
    }

    fn remove_file(&self, path: &Path) -> AppResult<()> {
        match fs::remove_file(path) {
            Ok(()) => self.sync_dir(),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => (),
            Err(_) => return Err(recovery_error()),
        }
        Ok(())
    }

    /// Stage the entire discard so an error keeps every open vault intact.
    /// A crash before the commit marker restores the staged encrypted files.
    pub(crate) fn remove_many<'a>(&self, ids: impl Iterator<Item = &'a str>) -> AppResult<()> {
        let mut paths = Vec::new();
        for path in ids.flat_map(|id| [self.path(id), self.rotation_path(id)]) {
            match fs::symlink_metadata(&path) {
                Ok(metadata) if metadata.is_file() || metadata.is_symlink() => paths.push(path),
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => (),
                _ => return Err(recovery_error()),
            }
        }
        if paths.is_empty() {
            return Ok(());
        }
        let staging = self.0.join(format!("{DISCARD_PREFIX}{}", Uuid::new_v4()));
        fs::create_dir(&staging).map_err(|_| recovery_error())?;
        let commit = (|| {
            for path in paths {
                let name = path.file_name().ok_or_else(recovery_error)?;
                fs::rename(&path, staging.join(name)).map_err(|_| recovery_error())?;
            }
            sync_directory(&staging);
            self.sync_dir();
            crate::fsutil::write_atomic(&staging.join(COMMITTED), b"").map_err(|_| recovery_error())?;
            sync_directory(&staging);
            Ok(())
        })();
        let _ = self.finish_discard(&staging);
        commit
    }

    fn finish_discard(&self, staging: &Path) -> AppResult<()> {
        let marker = staging.join(COMMITTED);
        if marker.is_file() {
            // Delete the marker last so interrupted cleanup never resurrects
            // an encrypted file the user explicitly discarded.
            for staged in fs::read_dir(staging).map_err(|_| recovery_error())? {
                let staged = staged.map_err(|_| recovery_error())?;
                if staged.file_name() != COMMITTED {
                    fs::remove_file(staged.path()).map_err(|_| recovery_error())?;
                }
            }
            sync_directory(staging);
            fs::remove_file(marker).map_err(|_| recovery_error())?;
            fs::remove_dir(staging).map_err(|_| recovery_error())?;
        } else {
            for staged in fs::read_dir(staging).map_err(|_| recovery_error())? {
                let staged = staged.map_err(|_| recovery_error())?;
                let name = staged.file_name();
                let Some(hash) = name
                    .to_str()
                    .and_then(|name| name.strip_suffix(".draft").or_else(|| name.strip_suffix(".rotation")))
                else {
                    continue;
                };
                if hash.len() != 64 || !hash.bytes().all(|byte| byte.is_ascii_hexdigit()) {
                    continue;
                }
                let path = self.0.join(&name);
                if !path.try_exists().map_err(|_| recovery_error())? {
                    fs::rename(staged.path(), path).map_err(|_| recovery_error())?;
                }
            }
            self.sync_dir();
            fs::remove_dir_all(staging).map_err(|_| recovery_error())?;
        }
        self.sync_dir();
        Ok(())
    }

    fn sync_dir(&self) {
        sync_directory(&self.0);
    }
}

fn sync_directory(path: &Path) {
    #[cfg(unix)]
    {
        // The namespace operation has already succeeded. An unsupported
        // directory sync must not make the caller roll back the mutation.
        let _ = File::open(path).and_then(|dir| dir.sync_all());
    }
    #[cfg(not(unix))]
    let _ = path;
}

#[cfg(test)]
mod tests {
    use keepass::config::KdfConfig;

    use crate::sync::sha256_hex;
    use crate::vault::{Registry, new_database_config, open_file};

    use super::*;

    const PASSWORD: &str = "fixture-password";
    const GROUP: &str = "unsaved-group";
    const FORM: &str = r#"{"password":"unsubmitted-value"}"#;

    fn write_vault(path: &Path) -> Vec<u8> {
        let mut config = new_database_config();
        config.kdf_config = KdfConfig::Aes { rounds: 10 };
        let db = Database::with_config(config);
        let mut bytes = vec![];
        db.save(&mut bytes, VaultKey::new(PASSWORD).database_key()).unwrap();
        fs::write(path, &bytes).unwrap();
        bytes
    }

    fn seed() -> (tempfile::TempDir, PathBuf, PathBuf, Registry, String) {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("vault.kdbx");
        let recovery = dir.path().join("recovery");
        write_vault(&path);
        let mut registry = Registry::with_recovery(recovery.clone());
        let id = registry.add(&path).unwrap().id;
        registry.install(&id, open_file(&path, PASSWORD).unwrap()).unwrap();
        (dir, path, recovery, registry, id)
    }

    fn create_unsaved_group(registry: &mut Registry, id: &str) {
        let root = registry.snapshot(id).unwrap().root.id;
        registry
            .mutate(id, None, |registry| registry.create_group(id, &root, GROUP))
            .unwrap();
    }

    #[test]
    fn credential_change_commits_unsaved_entries_and_reseals_editor_with_new_factors() {
        let (dir, path, recovery, mut registry, id) = seed();
        create_unsaved_group(&mut registry, &id);
        let session = registry.snapshot(&id).unwrap().editor_session;
        registry
            .checkpoint_editor(&id, session, 1, Some(zeroize::Zeroizing::new(FORM.to_owned())))
            .unwrap();
        let key_path = dir.path().join("vault.keyx");
        crate::vault::key::create_file(&key_path).unwrap();
        let replacement = VaultKey::from_factors(None, Some(&key_path)).unwrap();
        let prepared = registry
            .begin_credential_change(&id)
            .unwrap()
            .prepare(VaultKey::new(PASSWORD), replacement.clone(), false)
            .unwrap();
        let updated = registry.commit_credential_change(&id, prepared, 1, |_| Ok(())).unwrap();
        assert_eq!(updated.uses_key_file, Some(true));
        assert!(!updated.dirty);
        let updated = crate::vault::open_file_with_key(&path, replacement.clone()).unwrap();
        assert!(updated.db.meta.master_key_changed.is_some());
        assert!(updated.db.root().groups().any(|group| group.name == GROUP));
        assert!(matches!(open_file(&path, PASSWORD), Err(error) if error.code == "wrong_password"));

        let mut restarted = Registry::with_recovery(recovery);
        restarted.add(&path).unwrap();
        let (generation, _, draft) = restarted.begin_unlock(&id).unwrap();
        let draft = draft.unwrap();
        assert!(matches!(draft.decrypt(PASSWORD), Err(error) if error.code == "wrong_password"));
        let snap = restarted
            .finish_unlock(&id, generation, draft.decrypt_with_key(replacement).unwrap())
            .unwrap();
        assert_eq!(snap.editor_draft.as_deref(), Some(FORM));
        assert!(!snap.vault.dirty);
        assert!(!snap.recovery_conflict);
    }

    #[test]
    fn interrupted_rotation_selects_the_draft_for_the_committed_vault() {
        let (dir, path, recovery, mut registry, id) = seed();
        create_unsaved_group(&mut registry, &id);
        let original_hash = registry.source_hash(&id).unwrap().unwrap().to_owned();
        let key_file = dir.path().join("vault.key");
        fs::write(&key_file, [17; 32]).unwrap();
        let replacement = VaultKey::from_factors(None, Some(&key_file)).unwrap();
        let store = RecoveryStore::new(recovery);
        let (mut next, _, _) = store.load(&id).unwrap().unwrap().decrypt(PASSWORD).unwrap();
        next.key = replacement.clone();
        let data = crate::vault::serialize_verified(&next.db, replacement.database_key()).unwrap();
        next.source_hash = sha256_hex(&data);
        let draft = Draft::seal(&id, &next, false, Some(FORM), None).unwrap();
        store.stage_rotation(&id, &original_hash, &draft).unwrap();

        // A crash before the rename restores the old unsaved database.
        let before = store.load(&id).unwrap().unwrap();
        assert!(before.decrypt(PASSWORD).unwrap().2);
        assert!(matches!(before.decrypt_with_key(replacement.clone()), Err(error) if error.code == "wrong_password"));

        // A crash after the rename restores the editor with the new key.
        crate::fsutil::write_atomic(&path, &data).unwrap();
        let after = store.load(&id).unwrap().unwrap();
        assert!(matches!(after.decrypt(PASSWORD), Err(error) if error.code == "wrong_password"));
        let (open, editor, dirty) = after.decrypt_with_key(replacement).unwrap();
        assert_eq!(open.source_hash, next.source_hash);
        assert_eq!(editor.as_deref(), Some(FORM));
        assert!(!dirty);
    }

    #[test]
    fn rejected_credential_change_preserves_the_original_file_and_draft() {
        let (dir, path, recovery, mut registry, id) = seed();
        create_unsaved_group(&mut registry, &id);
        let original = fs::read(&path).unwrap();
        let store = RecoveryStore::new(recovery);
        let original_draft = fs::read(store.path(&id)).unwrap();
        let key_file = dir.path().join("new.key");
        fs::write(&key_file, [17; 32]).unwrap();
        let replacement = VaultKey::for_new_credentials(None, Some(&key_file), &path, &[]).unwrap();
        let prepared = registry
            .begin_credential_change(&id)
            .unwrap()
            .prepare(VaultKey::new(PASSWORD), replacement, false)
            .unwrap();
        fs::write(&key_file, [18; 32]).unwrap();
        let error = registry
            .commit_credential_change(&id, prepared, 1, |key| key.check_selected_file(Some(&key_file), &path, &[]))
            .unwrap_err();
        assert_eq!(error.code, "key_file_changed");
        assert_eq!(fs::read(&path).unwrap(), original);
        assert_eq!(fs::read(store.path(&id)).unwrap(), original_draft);
        assert!(!store.rotation_path(&id).exists());
        assert!(registry.is_dirty(&id));
    }

    #[test]
    fn encrypted_recovery_survives_restart_without_overwriting_changed_source() {
        let (_dir, path, recovery, mut registry, id) = seed();
        let original = fs::read(&path).unwrap();
        create_unsaved_group(&mut registry, &id);
        let session = registry.snapshot(&id).unwrap().editor_session;
        registry
            .checkpoint_editor(&id, session, 1, Some(FORM.to_owned().into()))
            .unwrap();
        assert_eq!(fs::read(&path).unwrap(), original);
        let saved = fs::read(RecoveryStore::new(recovery.clone()).path(&id)).unwrap();
        for secret in [PASSWORD, GROUP, FORM, "unsubmitted-value"] {
            assert!(!saved.windows(secret.len()).any(|bytes| bytes == secret.as_bytes()));
        }
        drop(registry);

        let replacement = write_vault(&path);
        let mut registry = Registry::with_recovery(recovery.clone());
        assert!(registry.add(&path).unwrap().dirty);
        let (generation, _, draft) = registry.begin_unlock(&id).unwrap();
        let draft = draft.unwrap();
        assert!(matches!(draft.decrypt("wrong"), Err(error) if error.code == "wrong_password"));
        let snapshot = registry
            .finish_unlock(&id, generation, draft.decrypt(PASSWORD).unwrap())
            .unwrap();
        assert!(snapshot.vault.dirty);
        assert!(snapshot.recovery_conflict);
        assert_eq!(snapshot.editor_draft.as_deref(), Some(FORM));
        assert_eq!(snapshot.root.children[0].name, GROUP);
        assert_ne!(snapshot.editor_session, session);
        assert_eq!(
            registry.checkpoint_editor(&id, session, 2, None).unwrap_err().code,
            "stale"
        );
        assert!(matches!(registry.prepare_save(&id, false), Err(error) if error.code == "external_change"));
        assert_eq!(fs::read(&path).unwrap(), replacement);
        let copy = fs::canonicalize(path.parent().unwrap()).unwrap().join("copy.kdbx");
        let (prepared, _) = registry.prepare_save_as(&id, &copy).unwrap();
        crate::fsutil::write_new(&copy, &prepared.data).unwrap();
        assert_eq!(open_file(&copy, PASSWORD).unwrap().db.num_entries(), 0);
        assert_eq!(open_file(&copy, PASSWORD).unwrap().db.num_groups(), 2);
        assert_eq!(fs::read(&path).unwrap(), replacement);
    }

    #[test]
    fn crash_after_disk_save_keeps_only_the_editor_form() {
        let (_dir, path, recovery, mut registry, id) = seed();
        create_unsaved_group(&mut registry, &id);
        let session = registry.snapshot(&id).unwrap().editor_session;
        registry
            .checkpoint_editor(&id, session, 1, Some(FORM.to_owned().into()))
            .unwrap();
        let prepared = registry.prepare_save(&id, false).unwrap();
        let committed_hash = sha256_hex(&prepared.data);
        registry.checkpoint_before_save(&id, &committed_hash).unwrap();
        crate::fsutil::replace_vault_checked(&path, &prepared.data, registry.source_hash(&id).unwrap().unwrap(), 1)
            .unwrap();
        drop(registry);

        let mut registry = Registry::with_recovery(recovery.clone());
        registry.add(&path).unwrap();
        let (generation, _, draft) = registry.begin_unlock(&id).unwrap();
        let snapshot = registry
            .finish_unlock(&id, generation, draft.unwrap().decrypt(PASSWORD).unwrap())
            .unwrap();
        assert!(!snapshot.vault.dirty);
        assert!(!snapshot.recovery_conflict);
        assert_eq!(snapshot.root.children[0].name, GROUP);
        assert_eq!(snapshot.editor_draft.as_deref(), Some(FORM));
        assert_eq!(registry.source_hash(&id).unwrap(), Some(committed_hash.as_str()));
        registry
            .checkpoint_editor(&id, snapshot.editor_session, 2, None)
            .unwrap();
        assert_eq!(
            registry
                .checkpoint_editor(&id, snapshot.editor_session, 1, Some(FORM.to_owned().into()))
                .unwrap_err()
                .code,
            "stale"
        );
        assert!(!RecoveryStore::new(recovery).has(&id));
    }

    #[test]
    fn missing_source_still_recovers_and_explicit_discard_removes_its_record() {
        let (_dir, path, recovery, mut registry, id) = seed();
        create_unsaved_group(&mut registry, &id);
        fs::remove_file(&path).unwrap();
        drop(registry);
        let mut registry = Registry::with_recovery(recovery.clone());
        let info = registry.add(Path::new(&id)).unwrap();
        assert!(info.missing && info.dirty && info.locked);
        let (_, _, draft) = registry.begin_unlock(&id).unwrap();
        assert!(draft.unwrap().decrypt(PASSWORD).is_ok());
        assert!(!registry.discard_recovery(&id).unwrap().dirty);
        assert!(!RecoveryStore::new(recovery).has(&id));
    }

    #[test]
    fn failed_recovery_write_rolls_back_the_database_mutation() {
        let (_dir, _path, recovery, mut registry, id) = seed();
        fs::write(recovery, b"blocks recovery directory creation").unwrap();
        let before = registry.snapshot(&id).unwrap();
        let error = registry
            .mutate(&id, None, |registry| registry.create_group(&id, &before.root.id, GROUP))
            .unwrap_err();
        assert_eq!(error.code, "recovery_failed");
        let after = registry.snapshot(&id).unwrap();
        assert!(!after.vault.dirty);
        assert_eq!(before.root.children.len(), after.root.children.len());
    }

    #[test]
    fn oversized_editor_survives_repeated_autolock_with_older_checkpoint_on_disk() {
        let (_dir, path, recovery, mut registry, id) = seed();
        let session = registry.snapshot(&id).unwrap().editor_session;
        registry
            .checkpoint_editor(&id, session, 1, Some(FORM.to_owned().into()))
            .unwrap();
        let latest = "x".repeat(MAX_EDITOR_BYTES + 1);
        assert_eq!(
            registry
                .checkpoint_editor(&id, session, 2, Some(latest.clone().into()))
                .unwrap_err()
                .code,
            "recovery_too_large"
        );
        let info = registry.idle_lock(Some(&id), Some(&latest)).unwrap();
        assert!(info[0].locked && info[0].volatile_draft);
        assert_eq!(registry.check_volatile_drafts().unwrap_err().code, "volatile_draft");
        for _ in 0..2 {
            let (generation, _, draft) = registry.begin_unlock(&id).unwrap();
            let unlocked = registry
                .finish_unlock(&id, generation, draft.unwrap().decrypt(PASSWORD).unwrap())
                .unwrap();
            assert_eq!(unlocked.editor_draft.as_deref(), Some(latest.as_str()));
            assert!(!unlocked.vault.volatile_draft);
            assert!(registry.check_volatile_drafts().is_ok());
            registry.idle_lock(None, None).unwrap();
        }
        drop(registry);

        let mut registry = Registry::with_recovery(recovery);
        registry.add(&path).unwrap();
        let (_, _, draft) = registry.begin_unlock(&id).unwrap();
        assert_eq!(draft.unwrap().decrypt(PASSWORD).unwrap().1.as_deref(), Some(FORM));
    }

    #[test]
    fn failed_batch_discard_preserves_open_vaults_and_their_recovery() {
        let (dir, _path, recovery, mut registry, first) = seed();
        create_unsaved_group(&mut registry, &first);
        let next_path = dir.path().join("second.kdbx");
        write_vault(&next_path);
        let second = registry.add(&next_path).unwrap().id;
        registry
            .install(&second, open_file(&next_path, PASSWORD).unwrap())
            .unwrap();
        create_unsaved_group(&mut registry, &second);
        let store = RecoveryStore::new(recovery);
        let first_before = fs::read(store.path(&first)).unwrap();
        fs::remove_file(store.path(&second)).unwrap();
        fs::create_dir(store.path(&second)).unwrap();
        assert!(matches!(registry.discard_open_recovery(), Err(error) if error.code == "recovery_failed"));
        assert_eq!(registry.snapshot(&first).unwrap().root.children[0].name, GROUP);
        assert_eq!(registry.snapshot(&second).unwrap().root.children[0].name, GROUP);
        assert_eq!(fs::read(store.path(&first)).unwrap(), first_before);
    }

    #[test]
    fn startup_rolls_back_uncommitted_discards_and_finishes_committed_ones() {
        let (_dir, _path, recovery, mut registry, id) = seed();
        create_unsaved_group(&mut registry, &id);
        drop(registry);
        let store = RecoveryStore::new(recovery.clone());
        let original = store.path(&id);
        let staging = recovery.join(format!("{DISCARD_PREFIX}{}", Uuid::new_v4()));
        for committed in [false, true] {
            fs::create_dir(&staging).unwrap();
            fs::rename(&original, staging.join(original.file_name().unwrap())).unwrap();
            if committed {
                fs::write(staging.join(COMMITTED), b"").unwrap();
            }
            let restored = RecoveryStore::new(recovery.clone());
            assert_eq!(restored.has(&id), !committed);
            assert!(!staging.exists());
        }
    }

    #[test]
    fn clean_exit_clears_an_open_editor_checkpoint_and_preserves_locked_recovery() {
        let (dir, _path, recovery, mut registry, locked) = seed();
        create_unsaved_group(&mut registry, &locked);
        registry.idle_lock(None, None).unwrap();
        let next_path = dir.path().join("second.kdbx");
        write_vault(&next_path);
        let open = registry.add(&next_path).unwrap().id;
        registry
            .install(&open, open_file(&next_path, PASSWORD).unwrap())
            .unwrap();
        let session = registry.snapshot(&open).unwrap().editor_session;
        registry
            .checkpoint_editor(&open, session, 1, Some(FORM.to_owned().into()))
            .unwrap();
        registry.prepare_clean_exit().unwrap();
        let store = RecoveryStore::new(recovery);
        assert!(!store.has(&open));
        assert!(store.has(&locked));
        assert_eq!(
            registry
                .checkpoint_editor(&open, session, 2, Some(FORM.to_owned().into()))
                .unwrap_err()
                .code,
            "stale"
        );
    }
}
