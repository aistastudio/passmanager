//! Интеграционные тесты синхронизации: два устройства одного аккаунта и настоящий сервер.
//!
//! Нужна отдельная тестовая PostgreSQL, см. server/README.md. База задаётся переменной
//! DATABASE_URL. Каждый тест поднимает свой сервер на свободном порту
//! с хранилищем во временной папке.

use std::path::PathBuf;
use std::time::Duration;

use passmanager_lib::dto::EntryInput;
use passmanager_lib::sync::client::{AuthOutcome, IfMatch, PushOutcome, SyncClient};
use passmanager_lib::sync::engine::{self, SyncAction, SyncOutcome};
use passmanager_lib::sync::session::Session;
use passmanager_lib::sync::sha256_hex;
use passmanager_lib::sync::state::VaultSync;
use passmanager_lib::vault::{self, Registry};
use passmanager_sync_protocol::meta;
use passmanager_sync_server::config::{BlobBackend, Config};
use passmanager_sync_server::{AppState as ServerState, db, serve, storage::BlobStore};
use tempfile::TempDir;

const PASSWORD: &str = "мастер-пароль";
const ACCOUNT_PASSWORD: &[u8] = b"account-password-123";
const DEFAULT_DATABASE_URL: &str = "postgres://passmanager:passmanager@localhost:55432/passmanager";

async fn start_server() -> (String, TempDir) {
    let url = std::env::var("DATABASE_URL").unwrap_or_else(|_| DEFAULT_DATABASE_URL.to_string());
    let pool = db::connect(&url)
        .await
        .expect("Тестовая PostgreSQL недоступна, проверьте DATABASE_URL");
    db::migrate(&pool).await.expect("миграции");

    let dir = tempfile::tempdir().expect("временная папка");
    let config = Config {
        bind: "127.0.0.1:0".parse().expect("адрес"),
        admin_bind: None,
        database_url: url,
        max_blob_bytes: 32 * 1024 * 1024,
        blobs: BlobBackend::Fs {
            root: dir.path().to_path_buf(),
        },
        access_token_ttl: Duration::from_secs(900),
        admin_session_ttl: Duration::from_secs(1800),
        admin_rp_id: "localhost".to_string(),
        admin_rp_origin: "http://localhost:8787".to_string(),
        web_static_dir: dir.path().join("web"),
        admin_static_dir: dir.path().join("admin"),
        public_url: None,
    };
    let state = ServerState::new(pool, BlobStore::fs(dir.path()), config)
        .await
        .expect("состояние сервера");

    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.expect("слушатель");
    let address = listener.local_addr().expect("адрес");
    tokio::spawn(async move {
        serve(state, listener).await.expect("сервер");
    });

    (format!("http://{address}"), dir)
}

/// Одно устройство: своя папка, свой файл базы, свой клиент и своё состояние привязки.
struct Device {
    base: String,
    _dir: TempDir,
    path: PathBuf,
    registry: Registry,
    vault_id: String,
    client: SyncClient,
    session: Option<Session>,
    device_id: Option<String>,
    link: Option<VaultSync>,
}

impl Device {
    async fn new(base: &str, name: &str) -> Self {
        Self::with_password(base, name, PASSWORD).await
    }

    async fn with_password(base: &str, name: &str, password: &str) -> Self {
        let dir = tempfile::tempdir().expect("папка устройства");
        let path = dir.path().join(format!("{name}.kdbx"));
        let (open, data) = vault::create_database(name, password).expect("создание базы");
        std::fs::write(&path, &data).expect("запись файла");

        let mut registry = Registry::default();
        let info = registry.install_new(path.clone(), open).expect("регистрация");
        let client = SyncClient::new(base, None).expect("клиент");

        Self {
            base: base.to_string(),
            _dir: dir,
            path,
            registry,
            vault_id: info.id,
            client,
            session: None,
            device_id: None,
            link: None,
        }
    }

    async fn register(&mut self, email: &str) {
        let outcome = self
            .client
            .register(email, ACCOUNT_PASSWORD)
            .await
            .expect("регистрация");
        self.establish(outcome);
    }

    async fn login(&mut self, email: &str) {
        let outcome = self.client.login(email, ACCOUNT_PASSWORD).await.expect("вход");
        self.establish(outcome);
    }

    fn establish(&mut self, outcome: AuthOutcome) {
        assert_eq!(outcome.tokens.status, "authenticated");
        let session = Session {
            server_url: self.base.clone(),
            device_token: outcome.tokens.device_token.clone().expect("токен устройства"),
            export_key: outcome.export_key,
            server_public_key: Some(outcome.server_public_key),
        };
        self.client = SyncClient::new(&self.base, Some(session.device_token.clone())).expect("клиент");
        self.device_id = outcome.tokens.device_id;
        self.session = Some(session);
    }

    fn key(&self) -> [u8; 32] {
        self.session.as_ref().expect("сессия").metadata_key()
    }

    fn root_group(&self) -> String {
        self.registry.snapshot(&self.vault_id).expect("снимок").root.id
    }

    fn add_entry(&mut self, title: &str, password: &str) -> String {
        let input = EntryInput {
            title: title.to_string(),
            username: "user".to_string(),
            password: password.to_string(),
            ..EntryInput::default()
        };
        let group = self.root_group();
        self.registry
            .create_entry(&self.vault_id, &group, &input)
            .expect("создание записи")
            .id
    }

    fn edit_entry(&mut self, entry_id: &str, title: &str, password: &str) {
        let input = EntryInput {
            title: title.to_string(),
            username: "user".to_string(),
            password: password.to_string(),
            ..EntryInput::default()
        };
        self.registry
            .update_entry(&self.vault_id, entry_id, &input)
            .expect("изменение записи");
    }

    /// Сохраняет базу в файл так же, как это делает команда приложения.
    fn save(&mut self) {
        let prepared = self.registry.prepare_save(&self.vault_id, false).expect("подготовка");
        std::fs::write(&prepared.path, &prepared.data).expect("запись файла");
        self.registry
            .mark_saved(&self.vault_id, prepared.revision)
            .expect("отметка сохранения");
    }

    fn file(&self) -> Vec<u8> {
        std::fs::read(&self.path).expect("чтение файла")
    }

    fn titles(&self) -> Vec<String> {
        let mut titles: Vec<String> = self
            .registry
            .snapshot(&self.vault_id)
            .expect("снимок")
            .entries
            .into_iter()
            .map(|entry| entry.title)
            .collect();
        titles.sort();
        titles
    }

    fn remote_id(&self) -> String {
        self.link.as_ref().expect("привязка").vault_id.clone()
    }

    /// Привязывает базу к облаку: текущий файл становится первой ревизией.
    async fn link_new(&mut self) {
        let data = self.file();
        let sha = sha256_hex(&data);
        let name = meta::encrypt_name(&self.key(), b"vault", "Общая база");
        let remote = self.client.create_vault(data, &name).await.expect("создание в облаке");
        self.link = Some(VaultSync {
            vault_id: remote.id,
            base_revision: remote.revision,
            synced_sha256: sha,
            name: "Общая база".to_string(),
            ..VaultSync::default()
        });
    }

    /// Подключается к существующей базе в облаке.
    async fn attach(&mut self, remote_id: &str) {
        let key = self.registry.key_of(&self.vault_id);
        let outcome = engine::adopt(&self.client, &self.path, remote_id, key)
            .await
            .expect("подключение");
        self.apply(outcome, remote_id);
    }

    async fn sync(&mut self) -> SyncOutcome {
        let link = self.link.clone().expect("привязка");
        let key = self.registry.key_of(&self.vault_id);
        let dirty = self.registry.is_dirty(&self.vault_id);
        let outcome = engine::sync(&self.client, &self.path, &link, key, dirty)
            .await
            .expect("синхронизация");
        self.apply(outcome, &link.vault_id)
    }

    /// Применяет результат так же, как команда приложения: обновляет открытую
    /// базу и локальное состояние.
    fn apply(&mut self, mut outcome: SyncOutcome, remote_id: &str) -> SyncOutcome {
        outcome.commit(&self.path).expect("сохранение");
        let SyncOutcome {
            replacement,
            action,
            base_revision,
            synced_sha256,
            reopened,
            reload_failed,
            merge,
            conflict_copy,
            backup,
            warnings,
        } = outcome;

        if let Some(open) = reopened {
            self.registry.install(&self.vault_id, open).expect("перечитывание");
        } else if reload_failed {
            self.registry.lock(&self.vault_id).expect("блокировка");
        }

        self.link = Some(VaultSync {
            vault_id: remote_id.to_string(),
            base_revision,
            synced_sha256: synced_sha256.clone(),
            name: "Общая база".to_string(),
            last_action: Some(action.as_str().to_string()),
            merge: merge.clone(),
            conflict_copy: conflict_copy.as_ref().map(|p| p.to_string_lossy().to_string()),
            ..VaultSync::default()
        });

        SyncOutcome {
            replacement,
            action,
            base_revision,
            synced_sha256,
            reopened: None,
            reload_failed,
            merge,
            conflict_copy,
            backup,
            warnings,
        }
    }

    /// Пароль записи и пароли всех её версий в истории — по идентификатору записи.
    fn passwords_with_history(&self, entry_id: &str, password: &str) -> Vec<String> {
        let open = vault::open_file(&self.path, password).expect("открытие файла");
        let mut passwords = Vec::new();
        for entry in open.db.iter_all_entries() {
            if entry.id().uuid().to_string() != entry_id {
                continue;
            }
            passwords.push(entry.get("Password").unwrap_or_default().to_string());
            let versions = entry
                .history
                .as_ref()
                .map(|history| history.get_entries().len())
                .unwrap_or(0);
            for index in 0..versions {
                if let Some(version) = entry.historical(index) {
                    passwords.push(version.get("Password").unwrap_or_default().to_string());
                }
            }
        }
        passwords.sort();
        passwords.dedup();
        passwords
    }
}

fn account_email() -> String {
    format!("{}@example.com", uuid::Uuid::new_v4().simple())
}

#[tokio::test]
async fn second_device_attaches_and_pulls_new_revision() {
    let (base, _server) = start_server().await;
    let email = account_email();

    let mut a = Device::new(&base, "Общая").await;
    a.add_entry("Первая", "pw1");
    a.save();
    a.register(&email).await;
    a.link_new().await;
    let remote_id = a.remote_id();

    let mut b = Device::new(&base, "Общая").await;
    b.login(&email).await;
    b.attach(&remote_id).await;
    assert_eq!(b.titles(), vec!["Первая"]);
    assert_eq!(b.file(), a.file(), "после подключения файлы совпадают");
    assert_eq!(b.link.as_ref().expect("привязка").base_revision, 1);

    a.add_entry("Вторая", "pw2");
    a.save();
    let pushed = a.sync().await;
    assert_eq!(pushed.action, SyncAction::Pushed);
    assert_eq!(pushed.base_revision, 2);

    let pulled = b.sync().await;
    assert_eq!(pulled.action, SyncAction::Pulled);
    assert_eq!(pulled.base_revision, 2);
    assert_eq!(b.titles(), vec!["Вторая", "Первая"]);
    assert_eq!(b.file(), a.file(), "файлы совпадают после получения");
    assert!(
        pulled.backup.is_some_and(|backup| backup.exists()),
        "резервная копия перед заменой"
    );

    assert_eq!(b.sync().await.action, SyncAction::UpToDate);
}

#[tokio::test]
async fn concurrent_edits_are_merged_without_loss() {
    let (base, _server) = start_server().await;
    let email = account_email();

    let mut a = Device::new(&base, "Общая").await;
    let entry = a.add_entry("Общая", "pw-исходный");
    a.save();
    a.register(&email).await;
    a.link_new().await;
    let remote_id = a.remote_id();

    let mut b = Device::new(&base, "Общая").await;
    b.login(&email).await;
    b.attach(&remote_id).await;

    // Оба устройства меняют одну и ту же запись по-разному.
    a.edit_entry(&entry, "Общая A", "pw-a");
    a.save();
    assert_eq!(a.sync().await.action, SyncAction::Pushed);

    b.edit_entry(&entry, "Общая B", "pw-b");
    b.save();
    let merged = b.sync().await;

    assert_eq!(merged.action, SyncAction::Merged);
    // Объединённая версия публикуется без промежуточного отката для других клиентов.
    assert!(merged.backup.as_ref().unwrap().exists());
    assert_eq!(merged.base_revision, 3);
    let report = merged.merge.expect("отчёт о слиянии");
    assert!(report.entries_updated >= 1, "запись обновлена слиянием: {report:?}");

    // Ни одна правка не потеряна: второй пароль лежит в истории записи.
    let passwords = b.passwords_with_history(&entry, PASSWORD);
    assert!(
        passwords.contains(&"pw-a".to_string()),
        "пароль A сохранён: {passwords:?}"
    );
    assert!(
        passwords.contains(&"pw-b".to_string()),
        "пароль B сохранён: {passwords:?}"
    );

    let pulled = a.sync().await;
    assert_eq!(pulled.action, SyncAction::Pulled);
    assert_eq!(pulled.base_revision, 3);
    assert_eq!(a.file(), b.file());
    let passwords_a = a.passwords_with_history(&entry, PASSWORD);
    assert!(passwords_a.contains(&"pw-a".to_string()) && passwords_a.contains(&"pw-b".to_string()));

    // Исходная B остаётся локальной резервной копией.
    let revisions = a.client.revisions(&remote_id).await.expect("история");
    assert_eq!(revisions.len(), 3);
    assert_eq!(revisions[0].revision, 3);
}

#[tokio::test]
async fn independent_entries_from_two_devices_are_both_kept() {
    let (base, _server) = start_server().await;
    let email = account_email();

    let mut a = Device::new(&base, "Общая").await;
    a.add_entry("Базовая", "pw");
    a.save();
    a.register(&email).await;
    a.link_new().await;
    let remote_id = a.remote_id();

    let mut b = Device::new(&base, "Общая").await;
    b.login(&email).await;
    b.attach(&remote_id).await;

    a.add_entry("Только A", "pw-a");
    a.save();
    b.add_entry("Только B", "pw-b");
    b.save();

    assert_eq!(a.sync().await.action, SyncAction::Pushed);
    let merged = b.sync().await;
    assert_eq!(merged.action, SyncAction::Merged);
    assert_eq!(b.titles(), vec!["Базовая", "Только A", "Только B"]);

    assert_eq!(a.sync().await.action, SyncAction::Pulled);
    assert_eq!(a.titles(), vec!["Базовая", "Только A", "Только B"]);
    assert_eq!(a.file(), b.file());
}

#[tokio::test]
async fn different_master_passwords_keep_both_versions() {
    let (base, _server) = start_server().await;
    let email = account_email();

    let mut a = Device::new(&base, "Общая").await;
    a.add_entry("Общая", "pw");
    a.save();
    a.register(&email).await;
    a.link_new().await;
    let remote_id = a.remote_id();

    // Устройство B работает со своей базой под другим мастер-паролем,
    // но привязано к той же базе в облаке.
    let mut b = Device::with_password(&base, "Другая", "другой-пароль").await;
    b.login(&email).await;
    b.add_entry("Локальная B", "pw-b");
    b.save();
    b.link = Some(VaultSync {
        vault_id: remote_id.clone(),
        base_revision: 1,
        synced_sha256: sha256_hex(&b.file()),
        name: "Общая база".to_string(),
        ..VaultSync::default()
    });

    a.add_entry("Новая A", "pw-a");
    a.save();
    assert_eq!(a.sync().await.action, SyncAction::Pushed);

    b.add_entry("Ещё B", "pw-b2");
    b.save();
    let outcome = b.sync().await;

    assert_eq!(outcome.action, SyncAction::KeptBoth);
    assert_eq!(
        outcome.base_revision, 2,
        "состояние указывает на ревизию удалённой версии"
    );
    assert_eq!(
        b.titles(),
        vec!["Ещё B", "Локальная B"],
        "локальная версия осталась основной"
    );

    let copy = outcome.conflict_copy.expect("копия удалённой версии");
    assert!(copy.exists());
    let remote_copy = vault::open_file(&copy, PASSWORD).expect("копия открывается паролем A");
    let titles: Vec<String> = remote_copy
        .db
        .iter_all_entries()
        .map(|entry| entry.get("Title").unwrap_or_default().to_string())
        .collect();
    assert!(titles.contains(&"Новая A".to_string()), "в копии версия A: {titles:?}");

    // На сервер при слиянии ничего не отправлялось: там по-прежнему две ревизии.
    let revisions = b.client.revisions(&remote_id).await.expect("история");
    assert_eq!(revisions.len(), 2);

    let pending = b.sync().await;
    assert_eq!(pending.action, SyncAction::KeptBoth);
    assert_eq!(pending.base_revision, 2);
    assert_eq!(b.client.revisions(&remote_id).await.expect("история").len(), 2);

    a.add_entry("Поздняя правка", "pw-a3");
    a.save();
    assert_eq!(a.sync().await.action, SyncAction::Pushed);
    let link = b.link.as_mut().unwrap();
    for remote in [false, true] {
        let stale = engine::resolve_choice(&b.client, &b.path, link, None, remote)
            .await
            .unwrap();
        assert_eq!(stale.action, SyncAction::KeptBoth);
        assert_eq!(stale.base_revision, 3);
        assert_eq!(std::fs::read(stale.conflict_copy.unwrap()).unwrap(), a.file());
        link.synced_sha256 = stale.synced_sha256;
    }
    link.base_revision = 3;
    let chosen = engine::resolve_choice(&b.client, &b.path, link, None, false)
        .await
        .unwrap();
    assert_eq!(chosen.action, SyncAction::Pushed);
    assert_eq!(chosen.base_revision, 4);
    assert_eq!(b.client.download(&remote_id, None).await.unwrap().1, b.file());
}

#[tokio::test]
async fn locked_vault_with_conflict_keeps_both_versions() {
    let (base, _server) = start_server().await;
    let email = account_email();

    let mut a = Device::new(&base, "Общая").await;
    a.add_entry("Общая", "pw");
    a.save();
    a.register(&email).await;
    a.link_new().await;
    let remote_id = a.remote_id();

    let mut b = Device::new(&base, "Общая").await;
    b.login(&email).await;
    b.attach(&remote_id).await;
    b.add_entry("Запись B", "pw-b");
    b.save();
    b.registry.lock(&b.vault_id).expect("блокировка");

    a.add_entry("Запись A", "pw-a");
    a.save();
    assert_eq!(a.sync().await.action, SyncAction::Pushed);

    let outcome = b.sync().await;
    assert_eq!(outcome.action, SyncAction::KeptBoth);
    assert!(outcome.conflict_copy.expect("копия").exists());
    assert!(
        outcome.warnings.iter().any(|w| w.contains("заблокирована")),
        "{:?}",
        outcome.warnings
    );
}

#[tokio::test]
async fn unsaved_changes_are_not_synchronized() {
    let (base, _server) = start_server().await;

    let mut a = Device::new(&base, "Общая").await;
    a.add_entry("Первая", "pw");
    a.save();
    a.register(&account_email()).await;
    a.link_new().await;
    assert_eq!(a.sync().await.action, SyncAction::UpToDate);

    let before = a.file();
    a.add_entry("Несохранённая", "pw");
    let outcome = a.sync().await;
    assert_eq!(outcome.action, SyncAction::Skipped);
    assert_eq!(a.file(), before, "файл не тронут");
}

#[tokio::test]
async fn restoring_revision_on_server_updates_local_file() {
    let (base, _server) = start_server().await;

    let mut a = Device::new(&base, "Общая").await;
    a.add_entry("Первая", "pw");
    a.save();
    a.register(&account_email()).await;
    a.link_new().await;
    let remote_id = a.remote_id();

    a.add_entry("Вторая", "pw2");
    a.save();
    assert_eq!(a.sync().await.base_revision, 2);

    let restored = a.client.restore(&remote_id, 1).await.expect("восстановление");
    assert_eq!(restored.revision, 3);

    let pulled = a.sync().await;
    assert_eq!(pulled.action, SyncAction::Pulled);
    assert_eq!(pulled.base_revision, 3);
    assert_eq!(a.titles(), vec!["Первая"], "локальный файл вернулся к ревизии 1");
}

#[tokio::test]
async fn server_rollback_never_replaces_a_newer_vault_or_rewinds_its_base() {
    let (base, _server) = start_server().await;
    let mut device = Device::new(&base, "Vault").await;
    device.register(&account_email()).await;
    device.link_new().await;
    let older = device.file();
    let remote_id = device.remote_id();

    // The local checkpoint survived a server restore to revision 1.
    // Check both a rekeyed local file and identical bytes at a newer base revision.
    let (rekeyed, newer) = vault::create_database("Vault", "new key").unwrap();
    device.registry.install(&device.vault_id, rekeyed).unwrap();
    for local in [newer, older.clone()] {
        std::fs::write(&device.path, &local).unwrap();
        let link = device.link.as_mut().unwrap();
        link.base_revision = 2;
        link.synced_sha256 = sha256_hex(&local);
        for action in [
            engine::sync(
                &device.client,
                &device.path,
                link,
                device.registry.key_of(&device.vault_id),
                false,
            )
            .await,
            engine::sync_incoming(&device.client, &device.path, link, None, false).await,
        ] {
            let Err(error) = action else {
                panic!("accepted a rolled-back revision")
            };
            assert_eq!(error.code, "sync_integrity");
        }
        assert_eq!(device.file(), local);
        assert_eq!(device.link.as_ref().unwrap().base_revision, 2);
    }
    assert_eq!(device.client.get_vault(&remote_id).await.unwrap().revision, 1);
    assert_eq!(device.client.download(&remote_id, None).await.unwrap().1, older);
}

#[tokio::test]
async fn manual_sync_rejects_bad_vaults_and_accepts_a_verified_new_key() {
    let (base, _server) = start_server().await;
    let mut device = Device::new(&base, "Vault").await;
    device.register(&account_email()).await;
    device.link_new().await;
    let before = device.file();
    let remote_id = device.remote_id();
    let link = device.link.as_ref().unwrap();

    std::fs::write(&device.path, &before[..12]).unwrap();
    let Err(error) = engine::sync(&device.client, &device.path, link, None, false).await else {
        panic!("pushed a truncated vault");
    };
    assert_eq!(error.code, "sync_integrity");
    assert_eq!(device.client.get_vault(&remote_id).await.unwrap().revision, 1);
    assert_eq!(device.client.download(&remote_id, None).await.unwrap().1, before);
    std::fs::write(&device.path, &before).unwrap();

    let mut corrupt = before.clone();
    let last_hmac = corrupt.len() - 36;
    corrupt[last_hmac] ^= 1;
    for (revision, bytes, key) in [
        (1, before[..12].to_vec(), None),
        (2, corrupt, device.registry.key_of(&device.vault_id)),
    ] {
        assert!(matches!(
            device
                .client
                .upload(&remote_id, bytes, IfMatch::Revision(revision))
                .await
                .unwrap(),
            PushOutcome::Created(_)
        ));
        let Err(error) = engine::sync(&device.client, &device.path, link, key, false).await else {
            panic!("accepted a damaged vault");
        };
        assert_eq!(error.code, "sync_integrity");
        assert_eq!(device.file(), before);
    }

    let (_, rekeyed) = vault::create_database("Vault", "new key").unwrap();
    assert!(matches!(
        device
            .client
            .upload(&remote_id, rekeyed.clone(), IfMatch::Revision(3))
            .await
            .unwrap(),
        PushOutcome::Created(_)
    ));
    let key = device.registry.key_of(&device.vault_id);
    let Err(error) = engine::sync_incoming(&device.client, &device.path, link, key.clone(), false).await else {
        panic!("accepted a key change during background sync");
    };
    assert_eq!(error.code, "sync_integrity");
    assert_eq!(device.file(), before);
    let outcome = engine::sync(&device.client, &device.path, link, key, false)
        .await
        .unwrap();
    assert!(outcome.reload_failed);
    assert_eq!(outcome.base_revision, 4);
    let applied = device.apply(outcome, &remote_id);
    assert_eq!(applied.action, SyncAction::Pulled);
    assert_eq!(device.file(), rekeyed);
    assert_eq!(std::fs::read(applied.backup.unwrap()).unwrap(), before);
    assert!(vault::open_file(&device.path, "new key").is_ok());
}

#[tokio::test]
async fn unlink_keeps_local_file_and_removes_remote() {
    let (base, _server) = start_server().await;

    let mut a = Device::new(&base, "Общая").await;
    a.add_entry("Первая", "pw");
    a.save();
    a.register(&account_email()).await;
    a.link_new().await;
    let remote_id = a.remote_id();
    let before = a.file();

    a.client.delete_vault(&remote_id).await.expect("удаление в облаке");
    assert!(
        a.client.get_vault(&remote_id).await.is_err(),
        "базы больше нет на сервере"
    );
    assert_eq!(a.file(), before, "локальный файл не тронут");
}

#[tokio::test]
async fn another_account_cannot_see_vaults() {
    let (base, _server) = start_server().await;

    let mut a = Device::new(&base, "Общая").await;
    a.add_entry("Секрет", "pw");
    a.save();
    a.register(&account_email()).await;
    a.link_new().await;
    let remote_id = a.remote_id();

    // Чужой аккаунт на том же сервере.
    let mut c = Device::new(&base, "Чужая").await;
    c.register(&account_email()).await;
    assert!(
        c.client.list_vaults().await.expect("список").is_empty(),
        "чужие базы не видны"
    );
    assert!(c.client.get_vault(&remote_id).await.is_err(), "чужая база недоступна");
    assert!(
        c.client.download(&remote_id, None).await.is_err(),
        "чужой блоб недоступен"
    );
    assert!(
        c.client
            .upload(
                &remote_id,
                b"overwrite".to_vec(),
                passmanager_lib::sync::client::IfMatch::Force
            )
            .await
            .is_err(),
        "чужую базу нельзя заменить"
    );
}

#[tokio::test]
async fn vault_names_are_encrypted_for_the_server() {
    let (base, _server) = start_server().await;

    let mut a = Device::new(&base, "Общая").await;
    a.register(&account_email()).await;
    a.link_new().await;

    let vaults = a.client.list_vaults().await.expect("список");
    assert_eq!(vaults.len(), 1);
    assert_ne!(vaults[0].name, "Общая база", "сервер видит только шифротекст");
    assert_eq!(
        meta::decrypt_name(&a.key(), b"vault", &vaults[0].name).expect("расшифровка"),
        "Общая база"
    );
}

#[tokio::test]
async fn revoked_device_loses_access() {
    let (base, _server) = start_server().await;
    let email = account_email();

    let mut a = Device::new(&base, "Общая").await;
    a.add_entry("Первая", "pw");
    a.save();
    a.register(&email).await;
    a.link_new().await;
    let remote_id = a.remote_id();

    let mut b = Device::new(&base, "Общая").await;
    b.login(&email).await;
    b.attach(&remote_id).await;
    assert_eq!(b.sync().await.action, SyncAction::UpToDate);

    // Первое устройство отзывает второе.
    let b_device = b.device_id.clone().expect("идентификатор устройства B");
    a.client.revoke_device(&b_device).await.expect("отзыв устройства");

    b.add_entry("После отзыва", "pw");
    b.save();
    let result = engine::sync(
        &b.client,
        &b.path,
        b.link.as_ref().expect("привязка"),
        b.registry.key_of(&b.vault_id),
        false,
    )
    .await;
    let Err(error) = result else {
        panic!("отозванное устройство не может синхронизироваться");
    };
    assert_eq!(error.code, "sync_unauthorized", "{}", error.message);
}

/// Явно запускается только для отдельного локального стека с открытой регистрацией.
#[tokio::test]
#[ignore = "set PASSMANAGER_TEST_PORT to the disposable Compose server's port"]
async fn compose_site_and_vault_roundtrip() {
    let port: u16 = std::env::var("PASSMANAGER_TEST_PORT")
        .expect("укажите порт тестового Compose")
        .parse()
        .unwrap();
    let base = format!("http://127.0.0.1:{port}");
    for (path, title) in [
        ("/", "менеджер паролей"),
        ("/account/", "Личный кабинет"),
        ("/admin/", "админ-панель"),
    ] {
        let response = reqwest::get(format!("{base}{path}")).await.unwrap();
        assert_eq!(response.status(), 200, "{path}");
        let html = response.text().await.unwrap();
        assert!(html.contains(title), "{path}");
        let script = html.split('"').find(|s| s.ends_with(".js")).expect("скрипт страницы");
        assert!(script.starts_with('/'));
        let asset = reqwest::get(format!("{base}{script}")).await.unwrap();
        assert_eq!(asset.status(), 200, "{script}");
        assert!(asset.headers()["content-type"].to_str().unwrap().contains("javascript"));
    }

    let email = account_email();
    let mut sender = Device::new(&base, "Временная").await;
    sender.add_entry("Проверка Compose", "test-only");
    sender.save();
    sender.register(&email).await;
    sender.link_new().await;
    let mut receiver = Device::new(&base, "Копия").await;
    receiver.login(&email).await;
    receiver.attach(&sender.remote_id()).await;
    sender.client.delete_account().await.expect("удаление тестового аккаунта");
    assert_eq!(receiver.titles(), vec!["Проверка Compose"]);
    assert!(receiver.file() == sender.file(), "KDBX должен совпадать побайтно");
}
