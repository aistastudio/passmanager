//! The OS credential store is authoritative for persistent browser identities.
//! Its local marker contains a snapshot identifier and no token or token hash.
use crate::sync::credentials::{CredentialStore, Interaction};
use base64::{Engine as _, engine::general_purpose::URL_SAFE_NO_PAD};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::fs::{self, File};
use std::io::{self, Read};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime};
use uuid::Uuid;

pub(super) const MAX_DEVICES: usize = 16;
pub(super) const STORE_KEY: &str = "browser-pairings-v1";
const MARKER_MAGIC: &[u8] = b"Passmanager browser v1\0";
const MARKER_LEN: usize = MARKER_MAGIC.len() + 16;
const WRITE_INTERVAL: Duration = Duration::from_secs(60);
const HEADER: usize = 17;
const RECORD: usize = 57;
const MAX_BYTES: usize = HEADER + MAX_DEVICES * RECORD;

#[derive(Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
pub(super) enum Client {
    Chrome,
    Edge,
    Brave,
    Chromium,
}

impl Client {
    fn byte(self) -> u8 {
        match self {
            Self::Chrome => 1,
            Self::Edge => 2,
            Self::Brave => 3,
            Self::Chromium => 4,
        }
    }

    fn from_byte(byte: u8) -> Option<Self> {
        match byte {
            1 => Some(Self::Chrome),
            2 => Some(Self::Edge),
            3 => Some(Self::Brave),
            4 => Some(Self::Chromium),
            _ => None,
        }
    }
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct Device {
    pub id: Uuid,
    pub client: Option<Client>,
    pub persistent: bool,
    pub last_used: u64,
}

type Devices = HashMap<String, Device>;

#[derive(Default)]
pub(super) struct Pairings {
    pub devices: Devices,
    marker: Option<PathBuf>,
    revision: Option<Uuid>,
    pub unavailable: bool,
    reset_required: bool,
    dirty: bool,
    last_write: Option<Instant>,
}

#[derive(Debug, PartialEq, Eq)]
pub(super) enum PairError {
    Cancelled,
    Storage,
}

impl Pairings {
    pub fn configure(&mut self, local_directory: &Path) {
        self.marker = Some(local_directory.join(STORE_KEY));
    }

    pub fn restore(&mut self, store: &dyn CredentialStore) {
        if self.reset_required || (self.revision.is_some() && !self.unavailable) {
            return;
        }
        self.unavailable = self.restore_snapshot(store).is_err();
    }

    fn restore_snapshot(&mut self, store: &dyn CredentialStore) -> Result<(), ()> {
        let marker = self.marker.as_deref().ok_or(())?;
        let Some(revision) = read_revision(marker)? else {
            return Ok(());
        };
        let value = store
            .get(STORE_KEY, Interaction::SilentIfIdle)
            .map_err(|_| ())?
            .ok_or(())?;
        self.merge_snapshot(revision, &value)
    }

    pub(super) fn retry_revision(&self) -> Result<Uuid, ()> {
        if self.reset_required || !self.unavailable {
            return Err(());
        }
        read_revision(self.marker.as_deref().ok_or(())?)?.ok_or(())
    }

    pub(super) fn finish_retry(&mut self, revision: Uuid, value: &str) -> Result<(), ()> {
        // Revocation or replacement while the OS prompt was open wins.
        if self.retry_revision()? != revision {
            return Err(());
        }
        self.merge_snapshot(revision, value)?;
        self.unavailable = false;
        Ok(())
    }

    fn merge_snapshot(&mut self, revision: Uuid, value: &str) -> Result<(), ()> {
        let mut devices = decode(revision, value).ok_or(())?;
        for (hash, device) in &self.devices {
            devices
                .entry(hash.clone())
                .or_insert_with(|| device.clone());
        }
        if devices.len() > MAX_DEVICES {
            return Err(());
        }
        self.devices = devices;
        self.revision = Some(revision);
        self.last_write = Some(Instant::now());
        Ok(())
    }

    pub fn pair(
        &mut self,
        hash: &str,
        client: Option<Client>,
        persistent: bool,
        store: &dyn CredentialStore,
        is_active: impl Fn() -> bool,
    ) -> Result<bool, PairError> {
        let persistent = persistent && client.is_some();
        // Even a temporary pairing can be a downgrade of an existing
        // persistent token. Restore first, so that its old record is removed.
        if self.unavailable {
            self.restore(store);
            if self.unavailable {
                return Err(PairError::Storage);
            }
        }
        let existing = self.devices.get(hash);
        if existing.is_none() && self.devices.len() >= MAX_DEVICES {
            return Err(PairError::Storage);
        }
        let reduced = !persistent && existing.is_some_and(|device| device.persistent);
        let device = Device {
            id: existing.map_or_else(Uuid::new_v4, |row| row.id),
            client,
            persistent,
            last_used: now_ms(),
        };
        if !is_active() {
            return Err(PairError::Cancelled);
        }
        if persistent || reduced {
            let previous = self.devices.clone();
            let mut next = previous.clone();
            next.insert(hash.to_owned(), device);
            self.replace(next, store, reduced)
                .map_err(|_| PairError::Storage)?;
            if !is_active() {
                // OS key storage can finish after a lock or sleep. Roll back
                // with a new revision to invalidate the stale snapshot.
                let _ = self.replace(previous, store, true);
                return Err(PairError::Cancelled);
            }
        } else {
            let previous = self.devices.insert(hash.to_owned(), device);
            if !is_active() {
                if let Some(previous) = previous {
                    self.devices.insert(hash.to_owned(), previous);
                } else {
                    self.devices.remove(hash);
                }
                return Err(PairError::Cancelled);
            }
        }
        Ok(persistent)
    }

    pub fn used(&mut self, hash: &str, store: &dyn CredentialStore) {
        let Some(device) = self.devices.get_mut(hash) else {
            return;
        };
        let now = now_ms();
        if now > device.last_used {
            device.last_used = now;
            self.dirty |= device.persistent;
        }
        if self
            .last_write
            .is_none_or(|write| write.elapsed() >= WRITE_INTERVAL)
        {
            self.flush(store);
        }
    }

    pub fn flush(&mut self, store: &dyn CredentialStore) {
        if self.dirty
            && !self.unavailable
            && let Some(revision) = self.revision
        {
            self.last_write = Some(Instant::now());
            // Authentication uses the snapshot already checked at startup. A failed
            // best-effort timestamp update leaves that snapshot in force.
            self.dirty = write_snapshot(store, revision, &self.devices).is_err();
        }
    }

    pub fn revoke(&mut self, hash: &str, store: &dyn CredentialStore) -> Result<(), ()> {
        let Some(device) = self.devices.remove(hash) else {
            return Ok(());
        };
        if device.persistent {
            self.replace(self.devices.clone(), store, true)?;
        }
        Ok(())
    }

    pub fn clear(&mut self, store: &dyn CredentialStore) -> Result<(), ()> {
        self.devices.clear();
        self.dirty = false;
        let Some(marker) = self.marker.as_deref() else {
            return Ok(());
        };
        // Retry writing an empty OS credential even when an earlier cleanup
        // already removed the marker.
        let existed = self.revision.is_some() || self.unavailable || !missing(marker);
        self.revision = None;
        let erased = remove_marker(marker);
        let cleared = if existed {
            write_snapshot(store, Uuid::new_v4(), &self.devices)
        } else {
            Ok(())
        };
        self.unavailable = erased.is_err() || cleared.is_err();
        self.reset_required = erased.is_err() && cleared.is_err();
        erased.and(cleared)
    }

    fn replace(
        &mut self,
        next: Devices,
        store: &dyn CredentialStore,
        revocation: bool,
    ) -> Result<(), ()> {
        if next.len() > MAX_DEVICES {
            return Err(());
        }
        let marker = self.marker.as_deref().ok_or(())?;
        if let Some(revision) = self.revision.filter(|_| !revocation) {
            // Atomically adding a device can leave the existing snapshot in
            // place if secure storage temporarily rejects the update.
            write_snapshot(store, revision, &next)?;
            self.devices = next;
            self.last_write = Some(Instant::now());
            self.dirty = false;
            return Ok(());
        }
        let revision = Uuid::new_v4();
        // Change the revision before updating the OS credential. After a partial
        // write, an old keyring snapshot cannot resurrect a revoked identity.
        if let Err(()) =
            write_marker(marker, revision).and_then(|_| write_snapshot(store, revision, &next))
        {
            // If changing the marker failed, try invalidating either side. An
            // error is still surfaced even when one side was successfully reset.
            self.reset_required = remove_marker(marker).is_err()
                && write_snapshot(store, revision, &Devices::new()).is_err();
            self.devices.retain(|_, device| !device.persistent);
            self.revision = None;
            self.unavailable = true;
            self.dirty = false;
            return Err(());
        }
        self.devices = next;
        self.last_write = Some(Instant::now());
        self.dirty = false;
        if self.devices.values().any(|device| device.persistent) {
            self.revision = Some(revision);
        } else {
            self.revision = None;
            self.unavailable = remove_marker(marker).is_err();
        }
        Ok(())
    }
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .ok()
        .and_then(|duration| duration.as_millis().try_into().ok())
        .unwrap_or_default()
}

fn missing(path: &Path) -> bool {
    path.symlink_metadata()
        .is_err_and(|e| e.kind() == io::ErrorKind::NotFound)
}

fn read_revision(path: &Path) -> Result<Option<Uuid>, ()> {
    match path.symlink_metadata() {
        Ok(meta) if meta.is_file() && meta.len() == MARKER_LEN as u64 => (),
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
        _ => return Err(()),
    }
    let mut bytes = Vec::new();
    File::open(path)
        .map_err(|_| ())?
        .take((MARKER_LEN + 1) as u64)
        .read_to_end(&mut bytes)
        .map_err(|_| ())?;
    let revision = bytes.strip_prefix(MARKER_MAGIC).ok_or(())?;
    Ok(Some(Uuid::from_slice(revision).map_err(|_| ())?))
}

fn write_marker(path: &Path, revision: Uuid) -> Result<(), ()> {
    fs::create_dir_all(path.parent().ok_or(())?).map_err(|_| ())?;
    let bytes = [MARKER_MAGIC, revision.as_bytes()].concat();
    if read_revision(path)?.is_some() {
        crate::fsutil::write_atomic(path, &bytes).map_err(|_| ())?;
    } else {
        crate::fsutil::write_new(path, &bytes).map_err(|_| ())?;
    }
    if !crate::fsutil::sync_parent(path) {
        return Err(());
    }
    Ok(())
}

fn remove_marker(path: &Path) -> Result<(), ()> {
    if read_revision(path)?.is_none() {
        return Ok(());
    }
    match fs::remove_file(path) {
        Ok(()) if crate::fsutil::sync_parent(path) => Ok(()),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
        _ => Err(()),
    }
}

fn write_snapshot(
    store: &dyn CredentialStore,
    revision: Uuid,
    devices: &Devices,
) -> Result<(), ()> {
    // Fixed-size records stay under Windows Credential Manager's size limit
    // (2,560 bytes) even after base64 and UTF-16 encoding.
    let mut data = vec![1];
    data.extend_from_slice(revision.as_bytes());
    for (hash, device) in devices.iter().filter(|(_, row)| row.persistent) {
        data.extend_from_slice(device.id.as_bytes());
        data.extend_from_slice(&hex::decode(hash).map_err(|_| ())?);
        data.push(device.client.ok_or(())?.byte());
        data.extend_from_slice(&device.last_used.to_le_bytes());
    }
    store
        .set_silent(STORE_KEY, &URL_SAFE_NO_PAD.encode(data))
        .map_err(|_| ())
}

fn decode(revision: Uuid, value: &str) -> Option<Devices> {
    if value.len() > (MAX_BYTES * 4).div_ceil(3) {
        return None;
    }
    let bytes = URL_SAFE_NO_PAD.decode(value).ok()?;
    if bytes.first() != Some(&1) || bytes.get(1..HEADER)? != revision.as_bytes() {
        return None;
    }
    let mut records = bytes.get(HEADER..)?.chunks_exact(RECORD);
    if !records.remainder().is_empty() || records.len() > MAX_DEVICES {
        return None;
    }
    let mut devices = Devices::new();
    let mut ids = HashSet::new();
    for record in &mut records {
        let id = Uuid::from_slice(&record[..16]).ok()?;
        let hash = hex::encode(&record[16..48]);
        let row = Device {
            id,
            client: Some(Client::from_byte(record[48])?),
            persistent: true,
            last_used: u64::from_le_bytes(record[49..57].try_into().ok()?),
        };
        if !ids.insert(id) || devices.insert(hash, row).is_some() {
            return None;
        }
    }
    Some(devices)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sync::credentials::MemoryStore;
    use std::cell::Cell;

    #[test]
    fn persistent_pairing_rolls_back_if_the_session_ends_during_storage() {
        let home = tempfile::tempdir().unwrap();
        let store = MemoryStore::default();
        let mut pairings = Pairings::default();
        pairings.configure(home.path());
        let existing = "a".repeat(64);
        let stale = "b".repeat(64);
        assert_eq!(
            pairings.pair(&existing, Some(Client::Chrome), true, &store, || true),
            Ok(true)
        );
        let active = Cell::new(true);
        assert_eq!(
            pairings.pair(&stale, Some(Client::Chrome), true, &store, || active
                .replace(false)),
            Err(PairError::Cancelled)
        );
        assert!(pairings.devices.contains_key(&existing));
        assert!(!pairings.devices.contains_key(&stale));

        let mut restored = Pairings::default();
        restored.configure(home.path());
        restored.restore(&store);
        assert!(restored.devices.contains_key(&existing));
        assert!(!restored.devices.contains_key(&stale));
    }

    #[test]
    fn late_keychain_retry_cannot_restore_a_revoked_device() {
        let home = tempfile::tempdir().unwrap();
        let store = MemoryStore::default();
        let mut saved = Pairings::default();
        saved.configure(home.path());
        let hash = "a".repeat(64);
        saved
            .pair(&hash, Some(Client::Chrome), true, &store, || true)
            .unwrap();

        let mut retry = Pairings::default();
        retry.configure(home.path());
        retry.unavailable = true;
        let revision = retry.retry_revision().unwrap();
        let value = store
            .get(STORE_KEY, Interaction::UserInitiated)
            .unwrap()
            .unwrap();
        saved.revoke(&hash, &store).unwrap();
        assert!(retry.finish_retry(revision, &value).is_err());
        assert!(retry.devices.is_empty());
    }

    #[test]
    fn unrelated_files_are_never_overwritten_or_deleted_on_revoke() {
        let home = tempfile::tempdir().unwrap();
        let marker = home.path().join(STORE_KEY);
        let unrelated = [42; MARKER_LEN];
        fs::write(&marker, unrelated).unwrap();
        assert!(write_marker(&marker, Uuid::new_v4()).is_err());
        assert!(remove_marker(&marker).is_err());
        assert_eq!(fs::read(&marker).unwrap(), unrelated);
    }

    #[test]
    fn full_snapshot_fits_windows_and_requires_the_current_marker() {
        let devices: Devices = (0..MAX_DEVICES)
            .map(|index| {
                let hash = crate::sync::sha256_hex(index.to_le_bytes().as_slice());
                (
                    hash,
                    Device {
                        id: Uuid::new_v4(),
                        persistent: true,
                        client: Some(Client::Chrome),
                        last_used: u64::MAX,
                    },
                )
            })
            .collect();
        let revision = Uuid::new_v4();
        let store = MemoryStore::default();
        write_snapshot(&store, revision, &devices).unwrap();
        let saved = store.get(STORE_KEY, Interaction::Silent).unwrap().unwrap();
        assert!(saved.encode_utf16().count() * 2 <= 2560);
        assert_eq!(decode(revision, &saved).unwrap().len(), MAX_DEVICES);
        assert!(decode(Uuid::new_v4(), &saved).is_none());
        assert!(decode(revision, &saved[..saved.len() - 3]).is_none());
    }
}
