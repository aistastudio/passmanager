//! Vault metadata stays inside KDBX. The file path is the identity used by sync and backups.
use super::*;
use crate::AppState;
use tauri::{AppHandle, Runtime, State};
use tauri_plugin_opener::OpenerExt;

impl Registry {
    fn rename_database(&mut self, id: &str, name: &str) -> AppResult<VaultSnapshot> {
        let name = name.trim();
        if name.is_empty() || name.chars().count() > 128 || name.chars().any(char::is_control) {
            return Err(AppError::invalid(
                "Укажите название базы длиной от 1 до 128 символов.",
            ));
        }
        let vault = self.get_mut(id)?;
        let open = vault.open.as_mut().ok_or_else(AppError::locked)?;
        if open.db.meta.database_name.as_deref() != Some(name) {
            let now = Times::now();
            open.db.meta.database_name = Some(name.into());
            open.db.meta.database_name_changed = Some(now);
            open.db.meta.settings_changed = Some(now);
            vault.touch();
        }
        self.snapshot(id)
    }
}

#[tauri::command(async)]
pub(crate) fn rename_vault(
    state: State<'_, AppState>,
    id: String,
    name: String,
) -> AppResult<VaultSnapshot> {
    state
        .registry()
        .mutate(&id, None, |registry| registry.rename_database(&id, &name))
}

#[tauri::command(async)]
pub(crate) fn reveal_vault<R: Runtime>(
    app: AppHandle<R>,
    state: State<'_, AppState>,
    id: String,
) -> AppResult<()> {
    let path = state.registry().path_of(&id)?;
    if !path.is_file() {
        return Err(AppError::not_found("база"));
    }
    app.opener()
        .reveal_item_in_dir(path)
        .map_err(|_| AppError::new("reveal_failed", "Не удалось показать файл базы."))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn encrypted_name_is_recoverable_without_renaming_file_or_leaking_when_locked() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("vault.kdbx");
        let (mut open, bytes) = create_database("Old", "test-password").unwrap();
        open.db.root_mut().add_entry().set_unprotected(fields::TITLE, "test-item");
        std::fs::write(&file, &bytes).unwrap();
        let mut registry = Registry::with_recovery(dir.path().join("recovery"));
        let id = registry.add(&file).unwrap().id;
        assert!(registry.rename_database(&id, "blocked").is_err());
        registry.install(&id, open).unwrap();
        for bad in [" ", "bad\nname", &"ю".repeat(129)] {
            assert!(registry.rename_database(&id, bad).is_err());
        }
        assert!(!registry.is_dirty(&id));
        let renamed = registry
            .mutate(&id, None, |r| r.rename_database(&id, " Личная "))
            .unwrap();
        assert_eq!(renamed.vault.name, "Личная");
        assert_eq!(registry.search("test-item", 1)[0].vault_name, "Личная");
        assert!(renamed.vault.dirty);
        assert_eq!(std::fs::read(&file).unwrap(), bytes);
        registry.idle_lock(None, None).unwrap();
        assert_eq!(registry.list()[0].name, "vault");
        assert!(registry.has_recovery(&id));
    }
}
