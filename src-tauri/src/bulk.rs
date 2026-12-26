use std::collections::HashSet;

use keepass::db::{Database, EntryId, EntryMut, EntryRef, GroupId, Icon, Times};
use serde::Deserialize;
use tauri::State;

use crate::AppState;
use crate::dto::VaultSnapshot;
use crate::error::{AppError, AppResult};

use super::{Registry, active_entry, check_destination, parse_entry_id, parse_group_id};

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct BulkRequest {
    vault_id: String,
    entry_ids: Vec<String>,
    action: BulkAction,
}

#[derive(Deserialize)]
#[serde(
    tag = "kind",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
enum BulkAction {
    Move {
        group_id: String,
    },
    Tags {
        tags: Vec<String>,
    },
    Copy {
        target_vault_id: String,
        group_id: String,
    },
    Delete {
        permanent: bool,
    },
}

#[tauri::command(async)]
pub(crate) fn apply_bulk(
    state: State<'_, AppState>,
    request: BulkRequest,
) -> AppResult<VaultSnapshot> {
    apply(&mut state.registry(), request)
}

fn apply(registry: &mut Registry, request: BulkRequest) -> AppResult<VaultSnapshot> {
    let BulkRequest {
        vault_id,
        entry_ids,
        action,
    } = request;
    let ids = entry_ids
        .iter()
        .map(|id| parse_entry_id(id))
        .collect::<AppResult<Vec<_>>>()?;
    let unique = ids.iter().copied().collect::<HashSet<_>>();
    if ids.is_empty() || ids.len() != unique.len() {
        return Err(AppError::invalid(
            "Выберите неповторяющиеся записи одной базы.",
        ));
    }

    let db = &registry
        .get(&vault_id)?
        .open
        .as_ref()
        .ok_or_else(AppError::locked)?
        .db;
    for &id in &ids {
        active_entry(db, id)?;
    }

    match action {
        BulkAction::Copy {
            target_vault_id,
            group_id,
        } => {
            if target_vault_id == vault_id {
                return Err(AppError::invalid("Выберите другую открытую базу."));
            }
            let group = parse_group_id(&group_id)?;
            registry.mutate_with_rollback(&target_vault_id, None, |registry| {
                copy_entries(registry, &vault_id, &target_vault_id, &ids, group)?;
                registry.snapshot(&target_vault_id)
            })
        }
        BulkAction::Delete { permanent } => {
            let actual_permanent = db.meta.recyclebin_enabled != Some(true);
            if permanent != actual_permanent {
                return Err(AppError::new(
                    "stale",
                    "Режим удаления изменился. Подтвердите удаление заново.",
                ));
            }
            registry.mutate_with_rollback(&vault_id, None, |registry| {
                for id in &entry_ids {
                    registry.delete_entry(&vault_id, id)?;
                }
                registry.snapshot(&vault_id)
            })
        }
        BulkAction::Move { group_id } => {
            let group = parse_group_id(&group_id)?;
            check_destination(db, group)?;
            registry.mutate_with_rollback(&vault_id, None, |registry| {
                let vault = registry.get_mut(&vault_id)?;
                let db = &mut vault.open.as_mut().ok_or_else(AppError::locked)?.db;
                if move_entries(db, &ids, group)? {
                    vault.touch();
                }
                registry.snapshot(&vault_id)
            })
        }
        BulkAction::Tags { tags } => {
            let tags = normalize_tags(&tags)?;
            registry.mutate_with_rollback(&vault_id, None, |registry| {
                let vault = registry.get_mut(&vault_id)?;
                let db = &mut vault.open.as_mut().ok_or_else(AppError::locked)?.db;
                if add_tags(db, &ids, &tags)? {
                    vault.touch();
                }
                registry.snapshot(&vault_id)
            })
        }
    }
}

fn move_entries(db: &mut Database, ids: &[EntryId], group: GroupId) -> AppResult<bool> {
    let mut changed = false;
    for &id in ids {
        let mut entry = db
            .entry_mut(id)
            .ok_or_else(|| AppError::not_found("запись"))?;
        if entry.as_ref().parent().id() == group {
            continue;
        }
        entry
            .track_changes()
            .move_to(group)
            .map_err(|_| AppError::not_found("группа"))?;
        changed = true;
    }
    Ok(changed)
}

fn normalize_tags(tags: &[String]) -> AppResult<Vec<&str>> {
    let mut result: Vec<&str> = Vec::new();
    for tag in tags
        .iter()
        .map(|tag| tag.trim())
        .filter(|tag| !tag.is_empty())
    {
        if tag.contains([',', ';']) || tag.chars().any(char::is_control) {
            return Err(AppError::invalid("Введите теги через запятую."));
        }
        if !result
            .iter()
            .any(|existing| existing.eq_ignore_ascii_case(tag))
        {
            result.push(tag);
        }
    }
    if result.is_empty() {
        return Err(AppError::invalid("Введите хотя бы один тег."));
    }
    Ok(result)
}

fn add_tags(db: &mut Database, ids: &[EntryId], tags: &[&str]) -> AppResult<bool> {
    let mut changed = false;
    for &id in ids {
        let mut entry = db
            .entry_mut(id)
            .ok_or_else(|| AppError::not_found("запись"))?;
        let added: Vec<_> = tags
            .iter()
            .filter(|tag| {
                !entry
                    .tags
                    .iter()
                    .any(|existing| existing.eq_ignore_ascii_case(tag))
            })
            .map(|tag| (*tag).to_owned())
            .collect();
        if added.is_empty() {
            continue;
        }
        entry.track_changes().edit(|entry| entry.tags.extend(added));
        changed = true;
    }
    Ok(changed)
}

fn copy_entries(
    registry: &mut Registry,
    source_id: &str,
    target_id: &str,
    ids: &[EntryId],
    group: GroupId,
) -> AppResult<()> {
    let index = |id| {
        registry
            .vaults
            .iter()
            .position(|vault| vault.id == id)
            .ok_or_else(|| AppError::not_found("база"))
    };
    let indices = [index(source_id)?, index(target_id)?];
    let [source, target] = registry
        .vaults
        .get_disjoint_mut(indices)
        .map_err(|_| AppError::invalid("Выберите другую открытую базу."))?;
    let source = &source.open.as_ref().ok_or_else(AppError::locked)?.db;
    let target_db = &mut target.open.as_mut().ok_or_else(AppError::locked)?.db;
    check_destination(target_db, group)?;
    let mut group = target_db
        .group_mut(group)
        .ok_or_else(|| AppError::not_found("группа"))?;
    for &id in ids {
        let entry = active_entry(source, id)?;
        let mut new_entry = group.add_entry();
        // KeePass adds each previous version at the front of the history.
        // Apply them oldest first, using the destination database's attachment and icon IDs.
        if let Some(history) = &entry.history {
            for index in (0..history.get_entries().len()).rev() {
                if let Some(version) = entry.historical(index) {
                    copy_entry_version(&mut new_entry, &version);
                    new_entry.track_changes();
                }
            }
        }
        copy_entry_version(&mut new_entry, &entry);
        new_entry.times.location_changed = Some(Times::now());
    }
    target.touch();
    Ok(())
}

fn copy_entry_version(target: &mut EntryMut<'_>, source: &EntryRef<'_>) {
    target.fields = source.fields.clone();
    target.autotype = source.autotype.clone();
    target.tags = source.tags.clone();
    target.times = source.times.clone();
    target.custom_data = source.custom_data.clone();
    target.foreground_color = source.foreground_color.clone();
    target.background_color = source.background_color.clone();
    target.override_url = source.override_url.clone();
    target.quality_check = source.quality_check;

    let removed_names: Vec<_> = target
        .as_ref()
        .attachments_named()
        .filter(|(name, _)| source.attachment_by_name(name).is_none())
        .map(|(name, _)| name.to_owned())
        .collect();
    for name in removed_names {
        target.remove_attachment_by_name(&name);
    }
    for (name, attachment) in source.attachments_named() {
        if target
            .as_ref()
            .attachment_by_name(name)
            .is_none_or(|old| old.data != attachment.data)
        {
            target.add_attachment(name, attachment.data.clone());
        }
    }
    if let Some(icon) = source.custom_icon() {
        let mut copied_icon = target.set_icon_custom_new(icon.data.clone());
        copied_icon.name = icon.name.clone();
        copied_icon.last_modification_time = icon.last_modification_time;
    } else if let Some(Icon::BuiltIn(icon_id)) = source.icon() {
        target.set_icon_builtin(*icon_id);
    } else {
        target.set_icon_none();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::vault::{OpenVault, VaultKey, new_database_config};
    use keepass::{config::KdfConfig, db::Value};

    fn fixture_db() -> Database {
        let mut config = new_database_config();
        config.kdf_config = KdfConfig::Aes { rounds: 2 };
        Database::with_config(config)
    }

    fn install(registry: &mut Registry, db: Database, name: &str) -> String {
        registry
            .install_new(
                name.into(),
                OpenVault {
                    db,
                    key: VaultKey::new("test"),
                    source_hash: String::new(),
                },
            )
            .unwrap()
            .id
    }

    fn request(vault_id: &str, ids: &[EntryId], action: BulkAction) -> BulkRequest {
        BulkRequest {
            vault_id: vault_id.into(),
            entry_ids: ids.iter().map(|id| id.to_string()).collect(),
            action,
        }
    }

    #[test]
    fn bulk_copy_preserves_protected_fields_attachment_history_and_tags_after_reopening() {
        let dir = tempfile::tempdir().unwrap();
        let mut registry = Registry::with_recovery(dir.path().into());
        let mut source = fixture_db();
        let mut source_root = source.root_mut();
        let mut entry = source_root.add_entry();
        let id = entry.id();
        entry.set_protected("Password", "old secret");
        entry.add_attachment("old.bin", Value::protected(vec![1, 2, 3]));
        entry.set_icon_custom_new(vec![7, 8]).name = Some("old icon".into());
        entry.track_changes();
        entry.set_protected("Password", "current secret");
        entry.set_protected("Custom", "private metadata");
        entry.remove_attachment_by_name("old.bin");
        entry.add_attachment("current.bin", Value::Unprotected(vec![4, 5, 6]));
        entry.tags = vec!["original".into()];
        entry.set_icon_builtin(5);
        let source_id = install(&mut registry, source, "source.kdbx");
        let source_generation = registry.generation(&source_id).unwrap();
        let target = fixture_db();
        let group = target.root().id();
        let target_id = install(&mut registry, target, "target.kdbx");

        apply(
            &mut registry,
            request(
                &source_id,
                &[id],
                BulkAction::Copy {
                    target_vault_id: target_id.clone(),
                    group_id: group.to_string(),
                },
            ),
        )
        .unwrap();
        assert_eq!(registry.generation(&source_id).unwrap(), source_generation);
        assert!(!registry.is_dirty(&source_id));
        assert!(registry.is_dirty(&target_id));
        let target = registry.get(&target_id).unwrap().open.as_ref().unwrap();
        let mut encrypted = Vec::new();
        target
            .db
            .save(&mut encrypted, target.key.database_key())
            .unwrap();
        let reopened = Database::parse(&encrypted, target.key.database_key()).unwrap();
        let result = reopened.iter_all_entries().next().unwrap();
        assert_ne!(result.id(), id);
        assert_eq!(result.parent().id(), group);
        assert_eq!(result.get_password(), Some("current secret"));
        assert!(result.fields["Password"].is_protected());
        assert!(result.fields["Custom"].is_protected());
        assert_eq!(result.get("Custom"), Some("private metadata"));
        assert_eq!(result.tags, ["original"]);
        assert_eq!(result.icon(), Some(&Icon::BuiltIn(5)));
        assert_eq!(
            result.attachment_by_name("current.bin").unwrap().data.get(),
            &[4, 5, 6]
        );
        let historic = result.historical(0).unwrap();
        assert_eq!(historic.get_password(), Some("old secret"));
        assert_eq!(
            historic.attachment_by_name("old.bin").unwrap().data.get(),
            &[1, 2, 3]
        );
        assert_eq!(historic.custom_icon().unwrap().data, vec![7, 8]);
        assert!(historic.attachment_by_name("current.bin").is_none());
    }

    #[test]
    fn validates_entire_selection_and_rolls_back_without_a_recovery_store() {
        let mut registry = Registry::default();
        let mut db = fixture_db();
        db.meta.recyclebin_enabled = Some(true);
        let mut root = db.root_mut();
        let first = root.add_entry().id();
        let second = root.add_entry().id();
        let group = root.add_group().id().to_string();
        let id = install(&mut registry, db, "source.kdbx");
        let generation = registry.generation(&id).unwrap();
        let tag = || BulkAction::Tags {
            tags: vec!["new".into()],
        };

        assert!(apply(&mut registry, request(&id, &[first, first], tag())).is_err());
        assert!(apply(&mut registry, request(&id, &[first, EntryId::new()], tag())).is_err());
        assert!(
            apply(
                &mut registry,
                request(
                    &id,
                    &[first, second],
                    BulkAction::Delete { permanent: true }
                )
            )
            .is_err()
        );
        let failed: AppResult<()> = registry.mutate_with_rollback(&id, None, |registry| {
            registry.delete_entry(&id, &first.to_string())?;
            Err(AppError::internal("simulated failure"))
        });
        assert!(failed.is_err());
        assert_eq!(registry.generation(&id).unwrap(), generation);
        assert!(!registry.is_dirty(&id));
        assert!(
            !registry
                .entry_detail(&id, &first.to_string())
                .unwrap()
                .in_recycle_bin
        );
        assert!(
            registry
                .entry_detail(&id, &first.to_string())
                .unwrap()
                .tags
                .is_empty()
        );

        apply(
            &mut registry,
            request(
                &id,
                &[first, second],
                BulkAction::Move {
                    group_id: group.clone(),
                },
            ),
        )
        .unwrap();
        apply(&mut registry, request(&id, &[first, second], tag())).unwrap();
        for entry in [first, second] {
            let detail = registry.entry_detail(&id, &entry.to_string()).unwrap();
            assert_eq!(detail.group_id, group);
            assert_eq!(detail.tags, ["new"]);
        }
        apply(
            &mut registry,
            request(&id, &[second], BulkAction::Delete { permanent: false }),
        )
        .unwrap();
        assert!(
            registry
                .entry_detail(&id, &second.to_string())
                .unwrap()
                .in_recycle_bin
        );
        assert!(
            apply(
                &mut registry,
                request(
                    &id,
                    &[first, second],
                    BulkAction::Delete { permanent: false }
                )
            )
            .is_err()
        );
        assert!(
            !registry
                .entry_detail(&id, &first.to_string())
                .unwrap()
                .in_recycle_bin
        );
    }
}
