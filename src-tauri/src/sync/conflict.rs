//! Сравнение конфликтных файлов. Через IPC уходят только типы отличий и открытые заголовки.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::time::{Duration, Instant};

use keepass::db::{Database, EntryRef};
use serde::Serialize;
use uuid::Uuid;

use crate::error::{AppError, AppResult};
use crate::vault::VaultKey;

const MAX_CHANGES: usize = 200;
const MAX_PREVIEWS: usize = 64;
const PREVIEW_TTL: Duration = Duration::from_secs(15 * 60);

#[derive(Clone, PartialEq, Eq)]
pub(crate) struct ConflictSnapshot {
    pub server_url: String,
    pub user_id: String,
    pub device_id: String,
    pub vault_id: String,
    pub remote_id: String,
    pub revision: i64,
    pub generation: Uuid,
    pub copy_generation: Option<Uuid>,
    pub path: PathBuf,
    pub local_sha: String,
    pub copy_path: PathBuf,
    pub remote_sha: String,
    pub remote_valid: bool,
}

#[derive(Default)]
pub(crate) struct ConflictTokens {
    previews: BTreeMap<String, (Uuid, Instant, ConflictSnapshot)>,
}

impl ConflictTokens {
    pub fn clear(&mut self) {
        self.previews.clear();
    }

    pub fn forget(&mut self, vault_id: &str) {
        self.previews.remove(vault_id);
    }

    pub fn issue(&mut self, snapshot: ConflictSnapshot) -> String {
        self.previews.retain(|_, (_, time, _)| time.elapsed() < PREVIEW_TTL);
        if self.previews.len() >= MAX_PREVIEWS
            && let Some(oldest) = self
                .previews
                .iter()
                .min_by_key(|(_, (_, time, _))| time)
                .map(|(id, _)| id.clone())
        {
            self.previews.remove(&oldest);
        }
        let token = Uuid::new_v4();
        self.previews
            .insert(snapshot.vault_id.clone(), (token, Instant::now(), snapshot));
        token.to_string()
    }

    pub fn take(&mut self, vault_id: &str, token: &str) -> AppResult<ConflictSnapshot> {
        let token = Uuid::parse_str(token).map_err(|_| stale())?;
        let (expected, time, _) = self.previews.get(vault_id).ok_or_else(stale)?;
        if *expected != token || time.elapsed() >= PREVIEW_TTL {
            return Err(stale());
        }
        self.previews
            .remove(vault_id)
            .map(|(_, _, snapshot)| snapshot)
            .ok_or_else(stale)
    }
}

pub(crate) fn stale() -> AppError {
    AppError::new("stale", "Версии или состояние базы изменились. Сравните их ещё раз.")
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ConflictPreview {
    pub token: String,
    pub copy_path: String,
    pub local_modified: Option<chrono::DateTime<chrono::Utc>>,
    pub local_size: usize,
    pub remote_size: usize,
    pub local_valid: bool,
    pub remote_valid: bool,
    pub changes: Vec<ConflictChange>,
    pub total: usize,
    pub reason: Option<&'static str>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub enum ConflictKind {
    LocalOnly,
    RemoteOnly,
    Modified,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ConflictChange {
    pub kind: ConflictKind,
    pub title: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub remote_title: Option<String>,
}

#[derive(Default)]
pub(crate) struct Comparison {
    pub changes: Vec<ConflictChange>,
    pub total: usize,
    pub reason: Option<&'static str>,
    pub local_valid: bool,
    pub remote_valid: bool,
}

pub(crate) fn compare(local: &[u8], remote: &[u8], key: Option<VaultKey>) -> Comparison {
    use crate::sync::engine;
    let mut result = Comparison {
        local_valid: engine::check_kdbx(local).is_ok(),
        remote_valid: engine::check_kdbx(remote).is_ok(),
        ..Comparison::default()
    };
    if !result.remote_valid {
        result.reason = Some("Облачная копия не является поддерживаемым файлом KDBX.");
        return result;
    }
    if !result.local_valid {
        result.reason = Some("Локальная версия не является поддерживаемым файлом KDBX.");
        return result;
    }
    let Some(key) = key else {
        result.reason = Some("Откройте базу, чтобы сравнить её записи.");
        return result;
    };
    let Ok(local) = Database::parse(local, key.database_key()) else {
        result.local_valid = false;
        result.reason = Some("Не удалось открыть локальный файл текущим ключом.");
        return result;
    };
    let remote = match engine::reopen_conflict(remote, Some(key)) {
        Ok((Some(open), _)) => open.db,
        Ok((None, _)) => {
            result.reason =
                Some("Не удалось открыть облачную копию текущим ключом. Возможно, используются разные мастер-пароли.");
            return result;
        }
        Err(_) => {
            result.remote_valid = false;
            result.reason = Some("Не удалось прочитать содержимое облачной базы.");
            return result;
        }
    };
    let local: BTreeMap<_, _> = local
        .iter_all_entries()
        .map(|entry| (entry.id().uuid(), entry))
        .collect();
    let mut remote: BTreeMap<_, _> = remote
        .iter_all_entries()
        .map(|entry| (entry.id().uuid(), entry))
        .collect();
    let mut changes = Vec::new();
    let mut total = 0;
    let mut record = |kind, entry: &EntryRef<'_>, other: Option<&EntryRef<'_>>| {
        total += 1;
        if changes.len() < MAX_CHANGES {
            changes.push(ConflictChange {
                kind,
                title: visible_title(entry),
                remote_title: other.map(visible_title),
            });
        }
    };
    for (id, entry) in local {
        match remote.remove(&id) {
            None => record(ConflictKind::LocalOnly, &entry, None),
            Some(other) if !entries_equal(&entry, &other) => record(ConflictKind::Modified, &entry, Some(&other)),
            Some(_) => (),
        }
    }
    for entry in remote.values() {
        record(ConflictKind::RemoteOnly, entry, None);
    }
    result.changes = changes;
    result.total = total;
    result
}

fn visible_title(entry: &EntryRef<'_>) -> String {
    entry
        .fields
        .get("Title")
        .filter(|value| !value.is_protected() && !value.is_empty())
        .map(|value| value.get().clone())
        .unwrap_or_else(|| "Без названия".into())
}

// Сравниваем значения, включая защищённые, внутри процесса. Номера вложений
// могут меняться при сериализации базы, поэтому сравниваются имена и содержимое.
fn entry_values_equal(a: &EntryRef<'_>, b: &EntryRef<'_>) -> bool {
    a.fields == b.fields
        && a.autotype == b.autotype
        && a.tags == b.tags
        && a.times == b.times
        && a.custom_data == b.custom_data
        && a.foreground_color == b.foreground_color
        && a.background_color == b.background_color
        && a.override_url == b.override_url
        && a.quality_check == b.quality_check
        && a.icon() == b.icon()
        && match (a.custom_icon(), b.custom_icon()) {
            (Some(a), Some(b)) => {
                a.name == b.name && a.last_modification_time == b.last_modification_time && a.data == b.data
            }
            (None, None) => true,
            _ => false,
        }
        && a.attachments_named().count() == b.attachments_named().count()
        && a.attachments_named().all(|(name, attachment)| {
            b.attachment_by_name(name)
                .is_some_and(|other| attachment.data == other.data)
        })
}

fn entries_equal(a: &EntryRef<'_>, b: &EntryRef<'_>) -> bool {
    if !entry_values_equal(a, b)
        || a.previous_parent().map(|group| group.id()) != b.previous_parent().map(|group| group.id())
    {
        return false;
    }
    // Включаем путь группы, чтобы увидеть как перемещение записи, так и переименование её группы.
    let mut a_group = Some(a.parent());
    let mut b_group = Some(b.parent());
    // В корректной базе число родителей не превышает число групп.
    for _ in 0..=a.database().num_groups() {
        match (&a_group, &b_group) {
            (Some(x), Some(y)) if x.id() == y.id() && x.name == y.name => {
                a_group = x.parent().map(|group| group.id()).and_then(|id| a.database().group(id));
                b_group = y.parent().map(|group| group.id()).and_then(|id| b.database().group(id));
            }
            (None, None) => break,
            _ => return false,
        }
    }
    if a_group.is_some() || b_group.is_some() {
        return false;
    }
    let history_count = |entry: &EntryRef<'_>| entry.history.as_ref().map_or(0, |history| history.get_entries().len());
    history_count(a) == history_count(b)
        && (0..history_count(a)).all(|index| match (a.historical(index), b.historical(index)) {
            (Some(a), Some(b)) => entry_values_equal(&a, &b),
            _ => false,
        })
}

#[cfg(test)]
mod tests {
    use super::*;
    use keepass::db::Value;

    fn bytes(db: &Database, key: &VaultKey) -> Vec<u8> {
        let mut bytes = vec![];
        db.save(&mut bytes, key.database_key()).unwrap();
        bytes
    }

    #[test]
    fn comparison_checks_secret_values_attachments_and_groups_and_only_returns_public_titles() {
        let (open, _) = crate::vault::create_database("Тест", "fixture").unwrap();
        let mut local = open.db;
        let key = open.key;
        let password_entry = local
            .root_mut()
            .add_entry()
            .edit(|entry| {
                entry.set_unprotected("Title", "Пароль изменился");
                entry.set_unprotected("UserName", "private-login");
                entry.set_protected("Password", "private-password-before");
            })
            .id();
        let attachment_entry = local
            .root_mut()
            .add_entry()
            .edit(|entry| {
                entry.set_protected("Title", "secret-title-1");
                entry.add_attachment(
                    "private-filename",
                    Value::protected(b"private-attachment-before".to_vec()),
                );
            })
            .id();
        let moved_entry = local
            .root_mut()
            .add_entry()
            .edit(|entry| {
                entry.set_unprotected("Title", "Перемещённая запись");
            })
            .id();
        let metadata_entry = local
            .root_mut()
            .add_entry()
            .edit(|entry| {
                entry.set_unprotected("Title", "Метаданные");
            })
            .id();
        let group = local.root_mut().add_group().id();
        let mut remote = local.clone();
        remote
            .entry_mut(password_entry)
            .unwrap()
            .set_protected("Password", "private-password-after");
        let mut attachment = remote.entry_mut(attachment_entry).unwrap();
        attachment.set_protected("Title", "secret-title-2");
        attachment.attachment_by_name_mut("private-filename").unwrap().data =
            Value::protected(b"private-attachment-after".to_vec());
        // Время записей специально оставляем прежним.
        remote.entry_mut(moved_entry).unwrap().move_to(group).unwrap();
        remote
            .entry_mut(metadata_entry)
            .unwrap()
            .tags
            .push("private-tag".into());
        let Comparison {
            changes, total, reason, ..
        } = compare(&bytes(&local, &key), &bytes(&remote, &key), Some(key));
        assert_eq!(total, 4);
        assert!(reason.is_none());
        let encoded = serde_json::to_string(&changes).unwrap();
        for secret in [
            "private-login",
            "private-password",
            "private-filename",
            "private-attachment",
            "private-tag",
            "secret-title",
        ] {
            assert!(!encoded.contains(secret));
        }
        assert!(encoded.contains("Без названия"));
        assert!(encoded.contains("Перемещённая запись"));
    }

    #[test]
    fn comparison_limits_output_but_counts_all_changes() {
        let (open, _) = crate::vault::create_database("Тест", "fixture").unwrap();
        let mut local = open.db;
        let key = open.key;
        let remote = local.clone();
        for _ in 0..MAX_CHANGES + 3 {
            local.root_mut().add_entry().set_unprotected("Title", "Добавлено");
        }
        let Comparison {
            changes, total, reason, ..
        } = compare(&bytes(&local, &key), &bytes(&remote, &key), Some(key));
        assert_eq!(total, MAX_CHANGES + 3);
        assert_eq!(changes.len(), MAX_CHANGES);
        assert!(reason.is_none());
    }
}
