use std::fs::File;
use std::path::Path;

use base64::{Engine as _, engine::general_purpose::STANDARD};
use keepass::DatabaseKey;
use keepass::config::KdfConfig;
use keepass::db::{CustomDataValue, Database, fields};
use passmanager_lib::dto::{CopyField, EntryInput, SearchFilters};
use passmanager_lib::vault::{Registry, new_database_config, open_file};
use serde_json::{Value, json};

fn install(registry: &mut Registry, path: &Path) -> String {
    let mut config = new_database_config();
    config.kdf_config = KdfConfig::Aes { rounds: 10 };
    let mut db = Database::with_config(config);
    db.meta.recyclebin_enabled = Some(true);
    db.save(
        &mut File::create(path).unwrap(),
        DatabaseKey::new().with_password("test"),
    )
    .unwrap();
    let id = registry.add(path).unwrap().id;
    registry.install(&id, open_file(path, "test").unwrap()).unwrap();
    id
}

fn create(registry: &mut Registry, id: &str, input: Value) -> String {
    let root = registry.snapshot(id).unwrap().root.id;
    registry
        .create_entry(id, &root, &serde_json::from_value(input).unwrap())
        .unwrap()
        .id
}

#[test]
fn expiry_and_favorite_are_persistent_kdbx_metadata() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("metadata.kdbx");
    let mut registry = Registry::default();
    let vault = install(&mut registry, &path);
    let input = json!({
        "title":"example", "username":"user", "password":"original-password",
        "totp":"JBSWY3DPEHPK3PXP", "expiresAt": 1600000000,
        "customFields":[{"key":"Secret", "value":"additional secret", "protected":true}]
    });
    let id = create(&mut registry, &vault, input.clone());
    let before = registry.entry_detail(&vault, &id).unwrap();
    assert_eq!(before.expires_at, Some(1_600_000_000));
    assert!(before.expired);
    assert!(!before.favorite);
    registry.set_favorite(&vault, &id, true).unwrap();
    let starred = registry.entry_detail(&vault, &id).unwrap();
    assert!(starred.favorite);
    assert_eq!(starred.password, before.password);
    assert_eq!(starred.totp, before.totp);
    assert_eq!(starred.custom_fields[0].value, before.custom_fields[0].value);
    assert_eq!(starred.history.len(), before.history.len() + 1);
    assert!(registry.snapshot(&vault).unwrap().entries[0].favorite);
    registry.set_favorite(&vault, &id, true).unwrap();
    assert_eq!(
        registry.entry_detail(&vault, &id).unwrap().history.len(),
        starred.history.len()
    );

    let mut omitted = input.clone();
    omitted.as_object_mut().unwrap().remove("expiresAt");
    let omitted: EntryInput = serde_json::from_value(omitted).unwrap();
    let updated = registry.update_entry(&vault, &id, &omitted).unwrap();
    assert_eq!(updated.expires_at, before.expires_at);
    assert!(updated.favorite);

    let prepared = registry.prepare_save(&vault, false).unwrap();
    std::fs::write(&path, &prepared.data).unwrap();
    registry.mark_saved(&vault, prepared.revision).unwrap();
    let db = open_file(&path, "test").unwrap().db;
    let entry = db.iter_all_entries().next().unwrap();
    assert_eq!(entry.times.expires, Some(true));
    assert_eq!(entry.times.expiry.and_utc().timestamp(), 1_600_000_000);
    let favorite = match entry.custom_data["Passmanager.Favorite"].value.as_ref().unwrap() {
        CustomDataValue::String(value) => value.clone(),
        CustomDataValue::Binary(value) => STANDARD.encode(value),
    };
    assert_eq!(favorite, "true");
    assert!(entry.get("Passmanager.Favorite").is_none());
    assert_eq!(entry.get(fields::PASSWORD), Some("original-password"));
    registry.lock(&vault).unwrap();
    registry.install(&vault, open_file(&path, "test").unwrap()).unwrap();
    let saved = registry.entry_detail(&vault, &id).unwrap();
    assert!(saved.favorite && saved.expired);
    let history = saved.history.len();
    let mut invalid = input.clone();
    invalid["expiresAt"] = json!(i64::MAX);
    invalid["password"] = json!("invalid mutation");
    assert_eq!(
        registry
            .update_entry(&vault, &id, &serde_json::from_value(invalid).unwrap())
            .unwrap_err()
            .code,
        "invalid_input"
    );
    assert!(!registry.is_dirty(&vault));
    assert_eq!(registry.entry_detail(&vault, &id).unwrap().history.len(), history);
    assert_eq!(
        registry.entry_detail(&vault, &id).unwrap().password,
        "original-password"
    );

    let mut cleared = input;
    cleared["expiresAt"] = Value::Null;
    let cleared = registry
        .update_entry(&vault, &id, &serde_json::from_value(cleared).unwrap())
        .unwrap();
    assert!(!cleared.expired);
    assert_eq!(cleared.expires_at, None);
    registry.set_favorite(&vault, &id, false).unwrap();
    assert!(!registry.entry_detail(&vault, &id).unwrap().favorite);
    assert!(registry.is_dirty(&vault));
    registry.delete_entry(&vault, &id).unwrap();
    assert!(registry.entry_detail(&vault, &id).unwrap().in_recycle_bin);
    assert!(registry.set_favorite(&vault, &id, true).is_err());
}

#[test]
fn history_restores_favorite_and_expiry_even_when_fields_did_not_change() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("history.kdbx");
    let mut registry = Registry::default();
    let vault = install(&mut registry, &path);
    let mut input = json!({
        "kind":"login", "title":"example", "username":"user", "password":"original-password",
        "tags":["tag"], "totp":"JBSWY3DPEHPK3PXP",
        "customFields":[{"key":"Secret", "value":"additional secret", "protected":true}]
    });
    let id = create(&mut registry, &vault, input.clone());
    registry.set_favorite(&vault, &id, true).unwrap();
    let restored = registry.restore_entry(&vault, &id, 0).unwrap();
    assert!(!restored.favorite);
    assert_eq!(restored.history.len(), 2);
    let restored = registry.restore_entry(&vault, &id, 0).unwrap();
    assert!(restored.favorite);
    assert_eq!(restored.history.len(), 3);

    input["expiresAt"] = json!(1_600_000_000);
    let expiring = registry
        .update_entry(&vault, &id, &serde_json::from_value(input.clone()).unwrap())
        .unwrap();
    assert!(expiring.expired && expiring.favorite);
    let restored = registry.restore_entry(&vault, &id, 0).unwrap();
    assert_eq!(restored.expires_at, None);
    assert!(!restored.expired);
    assert!(restored.favorite);
    let restored = registry.restore_entry(&vault, &id, 0).unwrap();
    assert_eq!(restored.expires_at, Some(1_600_000_000));
    assert!(restored.expired && restored.favorite);
    assert_eq!(restored.history.len(), 6);

    registry.set_favorite(&vault, &id, false).unwrap();
    input["expiresAt"] = Value::Null;
    input["kind"] = json!("server");
    registry
        .update_entry(&vault, &id, &serde_json::from_value(input).unwrap())
        .unwrap();
    let prepared = registry.prepare_save(&vault, false).unwrap();
    std::fs::write(&path, &prepared.data).unwrap();
    registry.mark_saved(&vault, prepared.revision).unwrap();
    registry.lock(&vault).unwrap();
    registry.install(&vault, open_file(&path, "test").unwrap()).unwrap();

    // В истории предыдущая версия со включённым сроком и выключенной звездой.
    let restored = registry.restore_entry(&vault, &id, 0).unwrap();
    assert_eq!(restored.expires_at, Some(1_600_000_000));
    assert!(restored.expired);
    assert!(!restored.favorite);
    // Восстановление добавило свежий снимок, поэтому более ранняя версия теперь имеет индекс 2.
    let restored = registry.restore_entry(&vault, &id, 2).unwrap();
    assert!(restored.favorite && restored.expired);
    assert_eq!(restored.expires_at, Some(1_600_000_000));
    assert_eq!(restored.password, "original-password");
    assert_eq!(restored.username, "user");
    assert_eq!(restored.tags, ["tag"]);
    assert_eq!(restored.custom_fields[0].value, "additional secret");
    assert_eq!(restored.kind.as_deref(), Some("server"));
    assert_eq!(restored.history.len(), 10);
    assert!(registry.is_dirty(&vault));
}

#[test]
fn report_counts_only_visible_passwords_and_expiry() {
    let directory = tempfile::tempdir().unwrap();
    let mut registry = Registry::default();
    let a = install(&mut registry, &directory.path().join("first.kdbx"));
    let b = install(&mut registry, &directory.path().join("second.kdbx"));
    let repeated = "same password 012345";
    let login = create(&mut registry, &a, json!({"title":"normal", "password":repeated}));
    let server = create(
        &mut registry,
        &b,
        json!({
            "title":"server", "kind":"server", "password":"短い🔐", "expiresAt":0,
            "customFields":[
                {"key":"Passmanager.Access.3.Password","value":repeated},
                {"key":"Passmanager.Access.4.Username","value":"key only"},
                {"key":"Passmanager.Access.4.PrivateKey","value":"short"},
                {"key":"Passmanager.Access.4.Passphrase","value":repeated}
            ]
        }),
    );
    let no_password = create(&mut registry, &a, json!({"title":"expired note","expiresAt":0}));
    let long = create(
        &mut registry,
        &a,
        json!({"title":"long", "password":"十二三四五六七八九十🔐🔑"}),
    );
    let recycled = create(
        &mut registry,
        &a,
        json!({"title":"recycled","password":"short","expiresAt":0}),
    );
    registry.delete_entry(&a, &recycled).unwrap();
    create(
        &mut registry,
        &a,
        json!({
            "title":"crypto","kind":"crypto","totp":"JBSWY3DPEHPK3PXP",
            "customFields":[{"key":"Seed phrase","value":repeated}]
        }),
    );

    let result = registry.password_report();
    let serialized = serde_json::to_value(&result).unwrap();
    assert_eq!(result.len(), 5);
    for (vault, entry, access, weak, reused, expired) in [
        (&a, &login, None, false, true, false),
        (&b, &server, Some("1"), true, false, true),
        (&b, &server, Some("3"), false, true, true),
        // A key-only account also inherits the host expiry. Its passphrase isn't a login password.
        (&b, &server, Some("4"), false, false, true),
        (&a, &no_password, None, false, false, true),
    ] {
        assert!(serialized.as_array().unwrap().contains(&json!({
            "vaultId":vault, "entryId":entry, "accessId":access, "weak":weak, "reused":reused, "expired":expired,
            "stale":false, "rotationOverdue":false, "rotationUpcoming":false, "sshKeyReused":false, "missingTotp":false
        })));
    }
    assert!(
        !result
            .iter()
            .any(|issue| issue.entry_id == long || issue.entry_id == recycled)
    );
    registry.lock(&b).unwrap();
    let after_lock = registry.password_report();
    assert_eq!(after_lock.len(), 1);
    assert_eq!(after_lock[0].entry_id, no_password);
}

#[test]
fn copy_uses_current_number_and_safe_identity() {
    let directory = tempfile::tempdir().unwrap();
    let mut registry = Registry::default();
    let vault = install(&mut registry, &directory.path().join("device.kdbx"));
    let mut input = json!({
        "title":"device", "kind":"server", "username":"primary","password":"primary-secret",
        "totp":"JBSWY3DPEHPK3PXP",
        "customFields":[
            {"key":"Passmanager.Access.1.Totp","value":"otpauth://totp/main?secret=MFRGGZDFMZTWQ2LK&digits=8"},
            {"key":"Passmanager.Access.3.Username","value":"backup"},
            {"key":"Passmanager.Access.3.Password","value":"backup-secret"},
            {"key":"Passmanager.Access.3.TOTP","value":"otpauth://totp/backup?secret=MFRGGZDFMZTWQ2LK&digits=7"}
        ]
    });
    let id = create(&mut registry, &vault, input.clone());
    let all = registry.search_with_filters(
        "",
        &SearchFilters {
            protocol: Some("SSH".into()),
            ..Default::default()
        },
        10,
    );
    let main = all[0].access.clone().unwrap();
    let backup = all[1].access.clone().unwrap();
    assert!(backup.has_password && backup.has_totp);
    let copy = |registry: &Registry, access_id, field, expected| {
        registry.entry_field_for_copy(&vault, &id, access_id, field, expected)
    };
    assert_eq!(
        copy(&registry, None, CopyField::Password, None).unwrap(),
        "primary-secret"
    );
    assert_eq!(copy(&registry, None, CopyField::Totp, None).unwrap().len(), 6);
    assert_eq!(
        copy(&registry, Some("1"), CopyField::Totp, Some(&main)).unwrap().len(),
        8
    );
    assert_eq!(
        copy(&registry, Some("3"), CopyField::Totp, Some(&backup))
            .unwrap()
            .len(),
        7
    );
    assert_eq!(
        copy(&registry, Some("3"), CopyField::Password, Some(&backup)).unwrap(),
        "backup-secret"
    );
    assert_eq!(
        copy(&registry, Some("3"), CopyField::Username, Some(&backup)).unwrap(),
        "backup"
    );
    assert!(copy(&registry, Some("3"), CopyField::Password, None).is_err());
    assert!(copy(&registry, Some("1"), CopyField::Password, Some(&backup)).is_err());

    input["customFields"][1]["value"] = json!("replacement");
    registry
        .update_entry(&vault, &id, &serde_json::from_value(input).unwrap())
        .unwrap();
    let error = copy(&registry, Some("3"), CopyField::Password, Some(&backup)).unwrap_err();
    assert_eq!(error.code, "access_changed");
    assert!(!error.message.contains("backup-secret"));
    registry.delete_entry(&vault, &id).unwrap();
    assert!(copy(&registry, None, CopyField::Password, None).is_err());
    registry.lock(&vault).unwrap();
    assert_eq!(
        copy(&registry, None, CopyField::Password, None).unwrap_err().code,
        "locked"
    );
}
