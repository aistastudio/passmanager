use std::fs::File;
use std::path::Path;

use chrono::Duration;
use keepass::DatabaseKey;
use keepass::config::KdfConfig;
use keepass::db::{Database, Times, fields};
use passmanager_lib::dto::{ExpiryFilter, SearchFilters, SearchHit};
use passmanager_lib::vault::{Registry, new_database_config, open_file};

const PASSWORD: &str = "test";

fn database() -> Database {
    let mut config = new_database_config();
    config.kdf_config = KdfConfig::Aes { rounds: 10 };
    Database::with_config(config)
}

fn install(registry: &mut Registry, db: &Database, path: &Path) -> String {
    db.save(
        &mut File::create(path).unwrap(),
        DatabaseKey::new().with_password(PASSWORD),
    )
    .unwrap();
    let id = registry.add(path).unwrap().id;
    registry.install(&id, open_file(path, PASSWORD).unwrap()).unwrap();
    id
}

fn access_ids(hits: &[SearchHit]) -> Vec<&str> {
    hits.iter()
        .map(|hit| hit.access.as_ref().unwrap().id.as_str())
        .collect()
}

#[test]
fn search_returns_matching_accesses_without_disclosing_protected_fields() {
    let dir = tempfile::tempdir().unwrap();
    let mut db = database();
    db.root_mut().add_entry().edit(|entry| {
        entry.set_unprotected(fields::TITLE, "Edge host");
        entry.set_unprotected(fields::URL, "192.0.2.1");
        entry.set_unprotected(fields::USERNAME, "ops-main");
        entry.set_unprotected(fields::PASSWORD, "primary-secret");
        entry.set_unprotected("Passmanager.DeviceType", "Сервер");
        entry.set_unprotected("Passmanager.Access.1.Protocol", "HTTPS");
        entry.set_unprotected("Passmanager.Access.3.Username", "ops-backup");
        entry.set_unprotected("Passmanager.Access.3.Port", "2222");
        entry.set_unprotected("Passmanager.Access.3.Role", "administrator");
        entry.set_unprotected("Passmanager.Access.3.Environment", "production");
        entry.set_unprotected("Passmanager.Address.1", "secondary.example");
        entry.set_unprotected("Passmanager.Access.3.Address", "secondary.example");
        entry.set_unprotected("Passmanager.Address.2", "unassigned.example");
        entry.set_protected("Passmanager.Address.3", "hidden-address.example");
        entry.set_unprotected("Passmanager.Access.8.Address", "hidden-address.example");
        // Старые базы могут содержать секреты без флага защиты и неполные доступы.
        entry.set_unprotected("Passmanager.Access.8.Password", "backup-secret");
        entry.set_unprotected("Passmanager.Access.8.PrivateKey", "private-key-secret");
        entry.set_unprotected("Passmanager.Access.8.Passphrase", "passphrase-secret");
        entry.set_unprotected("Passmanager.Access.8.Totp", "JBSWY3DPEHPK3PXP");
        entry.set_unprotected("Passmanager.Access.8.RotateAt", "2029-01-19");
        entry.set_protected("Passmanager.Access.8.Username", "protected-account");
        entry.set_protected("Passmanager.Access.8.Role", "protected-role");
        entry.set_protected("Passmanager.Access.8.Environment", "protected-env");
        entry.set_unprotected("Passmanager.Access.13.Password", "password-only-secret");
        entry.set_unprotected("PIN", "pin-secret");
        entry.set_unprotected("Card Number", "card-secret");
        entry.set_unprotected("API key", "api-secret");
        entry.set_unprotected("TOTP", "ONSWG4TFOQ");
        entry.set_unprotected("totp", "MZXW6YTBOI======");
        entry.tags.push("network".into());
    });
    db.root_mut().add_entry().edit(|entry| {
        entry.set_protected(fields::TITLE, "hidden-title");
        entry.set_protected(fields::USERNAME, "hidden-main");
        entry.set_protected(fields::URL, "https://hidden-url");
        entry.set_protected("Passmanager.Access.1.Protocol", "hidden-protocol");
        entry.set_protected("Passmanager.Access.1.Port", "hidden-port");
        entry.set_unprotected("Passmanager.DeviceType", "Сервер");
        entry.tags.push("visible-tag".into());
    });

    let mut registry = Registry::default();
    install(&mut registry, &db, &dir.path().join("devices.kdbx"));

    let hits = registry.search("OPS", 300);
    assert_eq!(access_ids(&hits), ["1", "3"]);
    assert_eq!(hits[0].entry.access_count, Some(4));
    let primary = hits[0].access.as_ref().unwrap();
    assert_eq!(
        (&*primary.username, &*primary.protocol, &*primary.port),
        ("ops-main", "HTTPS", "443")
    );
    assert_eq!(primary.address, "192.0.2.1");
    let backup = hits[1].access.as_ref().unwrap();
    assert_eq!(
        (&*backup.username, &*backup.protocol, &*backup.port),
        ("ops-backup", "SSH", "2222")
    );
    assert_eq!(
        (&*backup.address, &*backup.role, &*backup.environment),
        ("secondary.example", "administrator", "production")
    );
    for query in ["2222", "administrator", "production", "secondary.example"] {
        assert_eq!(access_ids(&registry.search(query, 300)), ["3"]);
    }
    for query in ["edge host", "192.0.2.1", "network", "unassigned.example"] {
        let hits = registry.search(query, 300);
        assert_eq!(hits.len(), 1);
        assert!(hits[0].access.is_none());
    }

    let ssh = SearchFilters {
        protocol: Some("ssh".into()),
        ..Default::default()
    };
    assert_eq!(access_ids(&registry.search_with_filters("ops", &ssh, 300)), ["3"]);
    assert_eq!(
        access_ids(&registry.search_with_filters("edge host", &ssh, 300)),
        ["3", "8", "13"]
    );
    assert_eq!(
        access_ids(&registry.search_with_filters("", &ssh, 300)),
        ["3", "8", "13"]
    );
    assert!(registry.search_with_filters("ops-main", &ssh, 300).is_empty());
    assert!(registry.search_with_filters("443", &ssh, 300).is_empty());
    let hits = registry.search_with_filters("", &ssh, 300);
    let redacted = hits[1].access.as_ref().unwrap();
    assert_eq!(
        (
            &*redacted.username,
            &*redacted.address,
            &*redacted.role,
            &*redacted.environment
        ),
        ("", "", "", "")
    );
    assert_eq!(redacted.port, "22");
    let hidden = registry.search("visible-tag", 300);
    assert_eq!(hidden.len(), 1);
    assert_eq!(
        (
            &*hidden[0].entry.title,
            &*hidden[0].entry.username,
            &*hidden[0].entry.url
        ),
        ("", "", "")
    );
    let all = registry.search_with_filters(
        "",
        &SearchFilters {
            kind: Some("server".into()),
            ..Default::default()
        },
        300,
    );
    let serialized = serde_json::to_string(&all).unwrap() + &serde_json::to_string(&hits).unwrap();
    for secret in [
        "primary-secret",
        "backup-secret",
        "private-key-secret",
        "passphrase-secret",
        "password-only-secret",
        "JBSWY3DPEHPK3PXP",
        "2029-01-19",
        "protected-account",
        "protected-role",
        "protected-env",
        "hidden-address.example",
        "pin-secret",
        "card-secret",
        "api-secret",
        "ONSWG4TFOQ",
        "MZXW6YTBOI======",
        "hidden-title",
        "hidden-main",
        "hidden-url",
        "hidden-protocol",
        "hidden-port",
    ] {
        assert!(registry.search(secret, 300).is_empty(), "{secret}");
        assert!(!serialized.contains(secret), "{secret}");
    }
}

#[test]
fn filters_only_include_visible_matching_entries_before_the_result_limit() {
    let dir = tempfile::tempdir().unwrap();
    let mut bulk = database();
    for _ in 0..305 {
        bulk.root_mut().add_entry().edit(|entry| {
            entry.set_unprotected(fields::TITLE, "record");
            entry.set_unprotected(fields::USERNAME, "bulk");
        });
    }
    let mut db = database();
    for (name, days) in [
        ("expired", Some(-3)),
        ("soon", Some(5)),
        ("valid", Some(60)),
        ("none", None),
    ] {
        db.root_mut().add_entry().edit(|entry| {
            entry.set_unprotected(fields::TITLE, format!("record {name}"));
            entry.set_unprotected(fields::USERNAME, "user");
            entry.tags.push("Selected".into());
            entry.times.expires = Some(days.is_some());
            entry.times.expiry = Times::now() + Duration::days(days.unwrap_or(-9));
        });
    }
    let bin = db.root_mut().add_group().id();
    db.meta.recyclebin_uuid = Some(bin.uuid());
    db.group_mut(bin).unwrap().add_group().add_entry().edit(|entry| {
        entry.set_unprotected(fields::TITLE, "record recycled");
        entry.tags.push("Selected".into());
    });

    let mut registry = Registry::default();
    install(&mut registry, &bulk, &dir.path().join("bulk.kdbx"));
    let id = install(&mut registry, &db, &dir.path().join("filtered.kdbx"));
    let locked = install(&mut registry, &db, &dir.path().join("locked.kdbx"));
    registry.lock(&locked).unwrap();

    assert_eq!(registry.search("record", 300).len(), 300);
    assert!(registry.search("", 300).is_empty());
    assert!(registry.search("record", 0).is_empty());
    let filters = SearchFilters {
        vault_id: Some(id.clone()),
        kind: Some("login".into()),
        tag: Some("selected".into()),
        ..Default::default()
    };
    assert_eq!(registry.search_with_filters("", &filters, 300).len(), 4);
    let tag_only = SearchFilters {
        tag: filters.tag.clone(),
        ..Default::default()
    };
    let hits = registry.search_with_filters("record", &tag_only, 300);
    assert_eq!(hits.len(), 4);
    assert!(hits.iter().all(|hit| hit.vault_id == id));
    for (expiry, titles) in [
        (ExpiryFilter::Expired, vec!["record expired"]),
        (ExpiryFilter::Soon, vec!["record soon"]),
        (ExpiryFilter::Valid, vec!["record soon", "record valid"]),
        (ExpiryFilter::None, vec!["record none"]),
    ] {
        let hits = registry.search_with_filters(
            "",
            &SearchFilters {
                expiry: Some(expiry),
                ..filters.clone()
            },
            300,
        );
        let mut actual: Vec<_> = hits.iter().map(|hit| hit.entry.title.as_str()).collect();
        actual.sort_unstable();
        assert_eq!(actual, titles);
    }
}
