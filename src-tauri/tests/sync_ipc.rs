//! Сквозная проверка команд синхронизации через настоящий IPC: аккаунт, привязка,
//! отправка, устройства, выход. Команды работают против живого сервера.
//!
//! Нужна отдельная тестовая PostgreSQL, см. server/README.md.

mod support;

use std::path::{Path, PathBuf};
use std::time::Duration;

use serde_json::{Value, json};
use tauri::ipc::{CallbackFn, InvokeBody};
use tauri::test::{INVOKE_KEY, MockRuntime, mock_builder};
use tauri::webview::InvokeRequest;
use tauri::{Manager, WebviewWindow, WebviewWindowBuilder};

use passmanager_lib::AppState;
use passmanager_lib::vault::Registry;
use passmanager_sync_server::config::{BlobBackend, Config};
use passmanager_sync_server::{AppState as ServerState, db, serve, storage::BlobStore};
use tempfile::TempDir;

const PASSWORD: &str = "мастер-пароль";
const ACCOUNT_PASSWORD: &str = "account-password-123";
const DEFAULT_DATABASE_URL: &str = "postgres://passmanager:passmanager@localhost:55432/passmanager";

struct Harness {
    webview: WebviewWindow<MockRuntime>,
    base_url: String,
    _server_dir: TempDir,
    work_dir: TempDir,
}

impl Harness {
    fn path(&self, name: &str) -> PathBuf {
        self.work_dir.path().join(name)
    }

    fn call(&self, cmd: &str, args: Value) -> Result<Value, Value> {
        tauri::test::get_ipc_response(
            &self.webview,
            InvokeRequest {
                cmd: cmd.into(),
                callback: CallbackFn(0),
                error: CallbackFn(1),
                url: support::local_origin(),
                body: InvokeBody::Json(args),
                headers: Default::default(),
                invoke_key: INVOKE_KEY.to_string(),
            },
        )
        .map(|body| body.deserialize::<Value>().expect("json"))
    }

    fn ok(&self, cmd: &str, args: Value) -> Value {
        self.call(cmd, args)
            .unwrap_or_else(|error| panic!("{cmd} вернул ошибку: {error}"))
    }

    fn err(&self, cmd: &str, args: Value) -> Value {
        self.call(cmd, args).expect_err("ожидалась ошибка")
    }
}

async fn harness() -> Harness {
    let url = std::env::var("DATABASE_URL").unwrap_or_else(|_| DEFAULT_DATABASE_URL.to_string());
    let pool = db::connect(&url)
        .await
        .expect("Тестовая PostgreSQL недоступна, проверьте DATABASE_URL");
    db::migrate(&pool).await.expect("миграции");

    let server_dir = tempfile::tempdir().expect("папка сервера");
    let config = Config {
        bind: "127.0.0.1:0".parse().expect("адрес"),
        admin_bind: None,
        database_url: url,
        max_blob_bytes: 32 * 1024 * 1024,
        blobs: BlobBackend::Fs {
            root: server_dir.path().to_path_buf(),
        },
        access_token_ttl: Duration::from_secs(900),
        admin_session_ttl: Duration::from_secs(1800),
        admin_rp_id: "localhost".to_string(),
        admin_rp_origin: "http://localhost:8787".to_string(),
        web_static_dir: server_dir.path().join("web"),
        admin_static_dir: server_dir.path().join("admin"),
        public_url: None,
    };
    let state = ServerState::new(pool, BlobStore::fs(server_dir.path()), config)
        .await
        .expect("состояние сервера");
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.expect("слушатель");
    let address = listener.local_addr().expect("адрес");
    tokio::spawn(async move {
        serve(state, listener).await.expect("сервер");
    });

    let work_dir = tempfile::tempdir().expect("рабочая папка");
    let app_dir = work_dir.path().join("config");
    std::fs::create_dir_all(&app_dir).expect("папка конфигурации");

    let webview = mock_webview(AppState::with_paths(
        Registry::default(),
        Some(app_dir.join("vaults.json")),
        Some(app_dir.join("sync.json")),
    ));

    Harness {
        webview,
        base_url: format!("http://{address}"),
        _server_dir: server_dir,
        work_dir,
    }
}

fn mock_webview(state: AppState) -> WebviewWindow<MockRuntime> {
    let app = passmanager_lib::with_handlers(mock_builder())
        .manage(state)
        .build(tauri::generate_context!())
        .expect("приложение собирается");
    match app.get_webview_window("main") {
        Some(window) => window,
        None => WebviewWindowBuilder::new(&app, "main", Default::default())
            .build()
            .expect("окно создаётся"),
    }
}

fn entry_input(title: &str, password: &str) -> Value {
    json!({
        "title": title,
        "username": "user",
        "password": password,
        "url": "",
        "notes": "",
        "kind": "login",
        "totp": null,
        "tags": [],
        "customFields": []
    })
}

#[tokio::test(flavor = "multi_thread")]
async fn credential_change_checks_and_synchronizes_linked_revisions() {
    use passmanager_lib::sync::client::{IfMatch, PushOutcome, SyncClient};
    use passmanager_lib::vault::open_file;

    let h = harness().await;
    h.ok("sync_set_server", json!({"url":h.base_url}));
    let email = format!("{}@example.com", uuid::Uuid::new_v4().simple());
    h.ok("sync_register", json!({"email":email,"password":ACCOUNT_PASSWORD}));
    let login = SyncClient::new(&h.base_url, None)
        .unwrap()
        .login(&email, ACCOUNT_PASSWORD.as_bytes())
        .await
        .unwrap();
    let second = SyncClient::new(&h.base_url, login.tokens.device_token).unwrap();
    let path = h.path("rotate.kdbx");
    let opened = h.ok("create_vault", json!({"path":path,"password":PASSWORD,"name":"Rotate"}));
    let id = opened["vault"]["id"].as_str().unwrap();
    let linked = h.ok("sync_link", json!({"vaultId":id}));
    let remote_id = linked["remoteId"].as_str().unwrap();
    let original = std::fs::read(&path).unwrap();

    let mut previous = open_file(&path, PASSWORD).unwrap();
    previous.db.meta.database_description = Some("new remote changes".into());
    let mut remote_bytes = Vec::new();
    previous.db.save(&mut remote_bytes, previous.key.database_key()).unwrap();
    assert!(matches!(
        second.upload(remote_id, remote_bytes.clone(), IfMatch::Revision(1)).await.unwrap(),
        PushOutcome::Created(_)
    ));
    let rotation = json!({"id":id,"currentPassword":PASSWORD,"newPassword":"new master"});
    assert_eq!(h.err("change_vault_credentials", rotation.clone())["code"], "credentials_sync_pending");
    assert_eq!(std::fs::read(&path).unwrap(), original);

    assert_eq!(h.ok("sync_now", json!({"vaultId":id}))["lastAction"], "pulled");
    assert_eq!(std::fs::read(&path).unwrap(), remote_bytes);
    h.ok("change_vault_credentials", rotation);
    assert_eq!(h.ok("sync_now", json!({"vaultId":id}))["lastAction"], "pushed");
    let rotated = std::fs::read(&path).unwrap();
    assert_eq!(second.download(remote_id, Some(3)).await.unwrap(), (3, rotated));

    // A racing write after successful local rotation stays on the server if it
    // uses the former credentials. The local file stays under the new key.
    let mut previous = open_file(&path, "new master").unwrap();
    h.ok("change_vault_credentials", json!({"id":id,"currentPassword":"new master","newPassword":"third"}));
    let local = std::fs::read(&path).unwrap();
    previous.db.meta.database_description = Some("racing old credentials".into());
    let mut race = Vec::new();
    previous.db.save(&mut race, previous.key.database_key()).unwrap();
    assert!(matches!(
        second.upload(remote_id, race.clone(), IfMatch::Revision(3)).await.unwrap(),
        PushOutcome::Created(_)
    ));
    let conflict = h.ok("sync_now", json!({"vaultId":id}));
    assert_eq!(conflict["lastAction"], "keptBoth");
    assert_eq!(second.download(remote_id, None).await.unwrap(), (4, race.clone()));
    assert_eq!(std::fs::read(&path).unwrap(), local);
    assert_eq!(std::fs::read(conflict["conflictCopy"].as_str().unwrap()).unwrap(), race);
}

#[tokio::test(flavor = "multi_thread")]
async fn sync_commands_over_ipc() {
    let h = harness().await;

    // Пока сервер не настроен и нет входа, команды отвечают понятной ошибкой.
    let config = h.ok("sync_config", json!({}));
    assert_eq!(config["serverUrl"], Value::Null);
    assert_eq!(config["account"], Value::Null);
    assert_eq!(
        h.err("sync_set_server", json!({ "url": "ftp://example.com" }))["code"],
        "invalid_input"
    );
    assert_eq!(h.err("sync_remote_vaults", json!({}))["code"], "sync_not_configured");

    let config = h.ok("sync_set_server", json!({ "url": h.base_url }));
    assert_eq!(config["serverUrl"], h.base_url.as_str());
    assert_eq!(h.err("sync_remote_vaults", json!({}))["code"], "sync_not_logged_in");

    // Регистрация аккаунта: пароль серверу не передаётся, в ответе — только статус.
    let email = format!("{}@example.com", uuid::Uuid::new_v4().simple());
    let registered = h.ok("sync_register", json!({ "email": email, "password": ACCOUNT_PASSWORD }));
    assert_eq!(registered["status"], "authenticated");
    assert_eq!(registered["email"], email.as_str());
    assert_eq!(h.ok("sync_config", json!({}))["account"]["email"], email.as_str());

    // База: создание, запись, сохранение, привязка.
    let path = h.path("a.kdbx");
    let created = h.ok(
        "create_vault",
        json!({ "path": path, "password": PASSWORD, "name": "Общая" }),
    );
    let vault_id = created["vault"]["id"].as_str().expect("id").to_string();
    let group = created["root"]["id"].as_str().expect("root").to_string();
    h.ok(
        "create_entry",
        json!({ "vaultId": vault_id, "groupId": group, "input": entry_input("Первая", "pw") }),
    );
    h.ok("save_vault", json!({ "id": vault_id, "allowUpgrade": false }));

    let linked = h.ok("sync_link", json!({ "vaultId": vault_id }));
    assert_eq!(linked["revision"], 1);
    assert_eq!(linked["lastAction"], "pushed");

    // Изменение и автоматическая отправка по команде синхронизации.
    h.ok(
        "create_entry",
        json!({ "vaultId": vault_id, "groupId": group, "input": entry_input("Вторая", "pw2") }),
    );
    h.ok("save_vault", json!({ "id": vault_id, "allowUpgrade": false }));
    let pushed = h.ok("sync_now", json!({ "vaultId": vault_id }));
    assert_eq!(pushed["lastAction"], "pushed");
    assert_eq!(pushed["revision"], 2);
    assert_eq!(pushed["localChanged"], false);

    // Устройства: список, переименование.
    let devices = h.ok("sync_devices", json!({}));
    let devices = devices.as_array().expect("массив");
    assert_eq!(devices.len(), 1);
    assert_eq!(devices[0]["current"], true);
    assert!(
        devices[0]["name"]
            .as_str()
            .unwrap_or_default()
            .starts_with("Passmanager на")
    );
    let device_id = devices[0]["id"].as_str().expect("id устройства").to_string();
    h.ok(
        "sync_rename_device",
        json!({ "deviceId": device_id, "name": "Ноутбук" }),
    );
    let devices = h.ok("sync_devices", json!({}));
    assert_eq!(devices[0]["name"], "Ноутбук", "название расшифровано на устройстве");

    let account = h.ok("sync_account", json!({}));
    assert_eq!(account["vaults"], 1);
    assert_eq!(account["devices"], 1);
    assert_eq!(
        h.ok("sync_revisions", json!({ "vaultId": vault_id }))
            .as_array()
            .expect("история")
            .len(),
        2
    );

    // Не показываем прежний успех, если база выпала из локального реестра.
    assert_eq!(h.ok("sync_all", json!({}))[0]["lastAction"], "upToDate");
    h.ok("remove_vault", json!({"id":vault_id}));
    let failed = h.ok("sync_all", json!({}));
    assert!(failed[0]["lastError"].is_string());
    assert!(failed[0]["lastAction"].is_null());
    let saved_status = h.ok("sync_config", json!({}));
    assert!(saved_status["vaults"][0]["lastError"].is_string());
    assert!(saved_status["vaults"][0]["lastAction"].is_null());
    h.ok("add_vault", json!({"path":path}));
    assert_eq!(h.ok("sync_all", json!({}))[0]["lastAction"], "upToDate");

    // Отвязка с удалением из облака: локальный файл остаётся.
    h.ok("sync_unlink", json!({ "vaultId": vault_id, "deleteRemote": true }));
    assert_eq!(h.ok("sync_config", json!({}))["vaults"], json!([]));
    assert!(Path::new(&path).exists(), "локальный файл остался");
    assert_eq!(h.ok("sync_remote_vaults", json!({})), json!([]));

    // Выход: учётные данные удалены, команды снова требуют входа.
    h.ok("sync_logout", json!({}));
    assert_eq!(h.ok("sync_config", json!({}))["account"], Value::Null);
    assert_eq!(h.err("sync_devices", json!({}))["code"], "sync_not_logged_in");

    // Неверный пароль: клиент не завершает вход.
    let wrong = h.err("sync_login", json!({ "email": email, "password": "wrong-password" }));
    assert_eq!(wrong["code"], "sync_wrong_password");

    // Повторный вход с правильным паролем.
    let logged_in = h.ok("sync_login", json!({ "email": email, "password": ACCOUNT_PASSWORD }));
    assert_eq!(logged_in["status"], "authenticated");
}

#[tokio::test(flavor = "multi_thread")]
async fn attach_refuses_dirty_vault_download_is_exclusive_and_links_are_scoped() {
    let h = harness().await;
    h.ok("sync_set_server", json!({"url":h.base_url}));
    let account =
        || json!({"email":format!("{}@example.com",uuid::Uuid::new_v4().simple()),"password":ACCOUNT_PASSWORD});
    let a = account();
    h.ok("sync_register", a.clone());
    let path = h.path("a.kdbx");
    let created = h.ok("create_vault", json!({"path":path,"name":"A","password":PASSWORD}));
    let id = &created["vault"]["id"];
    let remote = h.ok("sync_link", json!({"vaultId":id}));
    h.ok("sync_unlink", json!({"vaultId":id,"deleteRemote":false}));
    h.ok(
        "create_entry",
        json!({"vaultId":id,"groupId":created["root"]["id"],"input":entry_input("pending","test")}),
    );
    let before = h.ok("vault_snapshot", json!({"id":id}));
    let err = h.err("sync_attach", json!({"vaultId":id,"remoteId":remote["remoteId"]}));
    assert_eq!(err["code"], "dirty");
    assert_eq!(before, h.ok("vault_snapshot", json!({"id":id})));
    let copy = h.path("b.kdbx");
    let args = json!({"remoteId":remote["remoteId"],"path":copy});
    let download = h.ok("sync_download", args.clone());
    h.err("sync_download", args.clone());
    assert_eq!(std::fs::read(&copy).unwrap(), std::fs::read(path).unwrap());
    h.ok("remove_vault", json!({"id":download["vaultId"]}));
    std::fs::remove_file(&copy).unwrap();
    h.ok("sync_logout", json!({}));
    h.ok("sync_register", account());
    assert_eq!(h.ok("sync_config", json!({}))["vaults"], json!([]));
    // Removing the local file doesn't release the first account's cloud destination.
    assert_eq!(h.err("sync_download", args)["code"], "destination_linked");
    assert_eq!(h.err("create_key_file", json!({"path":copy}))["code"], "destination_linked");
    assert_eq!(h.err("save_vault_as", json!({"id":id,"path":copy}))["code"], "destination_linked");
    assert!(!copy.exists());
    h.ok("sync_logout", json!({}));
    h.ok("sync_login", a);
    assert_eq!(
        h.ok("sync_config", json!({}))["vaults"][0]["remoteId"],
        remote["remoteId"]
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn background_sync_checks_and_pulls_but_never_uploads_or_overwrites_local_changes() {
    use passmanager_lib::sync::client::{IfMatch, PushOutcome, SyncClient};

    let h = harness().await;
    h.ok("sync_set_server", json!({"url": h.base_url}));
    assert_eq!(h.ok("sync_server_config", json!({}))["registration"], "open");
    let email = format!("{}@example.com", uuid::Uuid::new_v4().simple());
    assert_eq!(
        h.err("sync_register", json!({"email":email,"password":"short"}))["code"],
        "invalid_input"
    );
    h.ok("sync_register", json!({"email":email,"password":ACCOUNT_PASSWORD}));
    let user_id = h.ok("sync_config", json!({}))["account"]["userId"]
        .as_str()
        .unwrap()
        .to_string();

    let path = h.path("background.kdbx");
    let created = h.ok("create_vault", json!({"path":path,"password":PASSWORD,"name":"Общая"}));
    let vault_id = created["vault"]["id"].as_str().unwrap().to_string();
    let linked = h.ok("sync_link", json!({"vaultId":vault_id}));
    let remote_id = linked["remoteId"].as_str().unwrap();
    let check = json!({"serverUrl":h.base_url,"userId":user_id});
    let pull = json!({"serverUrl":h.base_url,"userId":user_id,"vaultId":vault_id,"remoteId":remote_id,"revision":1});

    let first_check = h.ok("sync_check_updates", check.clone());
    assert_eq!(first_check[0]["remoteRevision"], 1);
    assert!(first_check[0]["lastCheckedAt"].is_string());

    // Новая ревизия другого устройства. До явной фоновой загрузки
    // проверка метаданных ничего не заменяет на диске.
    let login = SyncClient::new(&h.base_url, None)
        .unwrap()
        .login(&email, ACCOUNT_PASSWORD.as_bytes())
        .await
        .unwrap();
    let second = SyncClient::new(&h.base_url, login.tokens.device_token).unwrap();
    let (remote, bytes) = passmanager_lib::vault::create_database("Обновлённая", PASSWORD).unwrap();
    drop(remote);
    assert!(matches!(
        second
            .upload(remote_id, bytes.clone(), IfMatch::Revision(1))
            .await
            .unwrap(),
        PushOutcome::Created(_)
    ));
    let before = std::fs::read(&path).unwrap();
    let checked = h.ok("sync_check_updates", check.clone());
    assert_eq!(checked[0]["revision"], 1);
    assert_eq!(checked[0]["remoteRevision"], 2);
    assert_eq!(std::fs::read(&path).unwrap(), before);
    assert_eq!(h.ok("sync_background", pull.clone())["lastAction"], "pulled");
    assert_eq!(std::fs::read(&path).unwrap(), bytes);
    // Запоздавший запрос к прежней ревизии пропускается.
    assert_eq!(h.ok("sync_background", pull.clone()), Value::Null);
    let pull = json!({"serverUrl":h.base_url,"userId":user_id,"vaultId":vault_id,"remoteId":remote_id,"revision":2});

    // Создаём локальную правку; фон не перезаписывает её и не отправляет.
    let snapshot = h.ok("vault_snapshot", json!({"id":vault_id}));
    let new_group = snapshot["root"]["id"].as_str().unwrap();
    h.ok(
        "create_entry",
        json!({"vaultId":vault_id,"groupId":new_group,"input":entry_input("Локальная","pw")}),
    );
    assert_eq!(h.ok("sync_background", pull.clone())["lastAction"], "skipped");
    assert_eq!(std::fs::read(&path).unwrap(), bytes);
    h.ok("save_vault", json!({"id":vault_id,"allowUpgrade":false}));
    let local = std::fs::read(&path).unwrap();
    assert_ne!(local, bytes);
    let skipped = h.ok("sync_background", pull.clone());
    assert_eq!(skipped["lastAction"], "skipped");
    assert!(skipped["lastWarning"].as_str().unwrap().contains("вручную"));
    assert_eq!(second.get_vault(remote_id).await.unwrap().revision, 2);
    assert_eq!(std::fs::read(&path).unwrap(), local);

    let wrong =
        json!({"serverUrl":h.base_url,"userId":"different","vaultId":vault_id,"remoteId":remote_id,"revision":2});
    assert_eq!(h.ok("sync_background", wrong), Value::Null);
    assert_eq!(
        h.ok(
            "sync_check_updates",
            json!({"serverUrl":h.base_url,"userId":"different"})
        ),
        json!([])
    );
    // Явная синхронизация обеспечивает повтор отправки после фоновой проверки.
    assert_eq!(h.ok("sync_now", json!({"vaultId":vault_id}))["lastAction"], "pushed");
    assert_eq!(second.get_vault(remote_id).await.unwrap().revision, 3);
}

#[tokio::test(flavor = "multi_thread")]
async fn background_sync_rejects_bad_revision_without_replacing_working_database() {
    use passmanager_lib::sync::client::{IfMatch, PushOutcome, SyncClient};

    let h = harness().await;
    h.ok("sync_set_server", json!({"url":h.base_url}));
    let email = format!("{}@example.com", uuid::Uuid::new_v4().simple());
    h.ok("sync_register", json!({"email":email,"password":ACCOUNT_PASSWORD}));
    let user_id = h.ok("sync_config", json!({}))["account"]["userId"]
        .as_str()
        .unwrap()
        .to_string();
    let path = h.path("working.kdbx");
    let created = h.ok(
        "create_vault",
        json!({"path":path,"password":PASSWORD,"name":"Working"}),
    );
    let vault_id = created["vault"]["id"].as_str().unwrap().to_string();
    let linked = h.ok("sync_link", json!({"vaultId":vault_id}));
    let remote_id = linked["remoteId"].as_str().unwrap();
    let before = std::fs::read(&path).unwrap();

    let login = SyncClient::new(&h.base_url, None)
        .unwrap()
        .login(&email, ACCOUNT_PASSWORD.as_bytes())
        .await
        .unwrap();
    let second = SyncClient::new(&h.base_url, login.tokens.device_token).unwrap();
    let (_, wrong_password) = passmanager_lib::vault::create_database("New key", "new-password").unwrap();
    assert!(matches!(
        second
            .upload(remote_id, wrong_password, IfMatch::Revision(1))
            .await
            .unwrap(),
        PushOutcome::Created(_)
    ));
    let request = json!({"serverUrl":h.base_url,"userId":user_id,"vaultId":vault_id,"remoteId":remote_id,"revision":1});
    let error = h.err("sync_background", request.clone());
    assert_eq!(error["code"], "sync_integrity");
    assert_eq!(std::fs::read(&path).unwrap(), before);
    assert_eq!(h.ok("vault_snapshot", json!({"id":vault_id}))["vault"]["locked"], false);

    h.ok("lock_vault", json!({"id":vault_id}));
    assert!(matches!(
        second
            .upload(remote_id, b"not a database".to_vec(), IfMatch::Revision(2))
            .await
            .unwrap(),
        PushOutcome::Created(_)
    ));
    h.err("sync_background", request);
    assert_eq!(std::fs::read(&path).unwrap(), before);
    assert_eq!(h.ok("sync_config", json!({}))["vaults"][0]["revision"], 1);

    // Имитация восстановления старой резервной копии на сервере.
    h.webview
        .state::<AppState>()
        .sync()
        .vaults
        .get_mut(&vault_id)
        .unwrap()
        .base_revision = 99;
    let check = h.ok("sync_check_updates", json!({"serverUrl":h.base_url,"userId":user_id}));
    assert!(
        check[0]["lastCheckError"]
            .as_str()
            .unwrap()
            .contains("старше локальной")
    );
    let error = h.err(
        "sync_background",
        json!({"serverUrl":h.base_url,"userId":user_id,"vaultId":vault_id,"remoteId":remote_id,"revision":99}),
    );
    assert_eq!(error["code"], "sync_integrity");
    assert_eq!(std::fs::read(&path).unwrap(), before);
    h.ok("sync_delete_account", json!({}));
}

#[tokio::test(flavor = "multi_thread")]
async fn conflict_preview_checks_snapshots_and_moves_cloud_link_without_upload() {
    use passmanager_lib::sync::client::{IfMatch, PushOutcome, SyncClient};
    use std::fs;

    let h = harness().await;
    h.ok("sync_set_server", json!({"url":h.base_url}));
    let email = format!("{}@example.com", uuid::Uuid::new_v4().simple());
    h.ok("sync_register", json!({"email":email,"password":ACCOUNT_PASSWORD}));
    let path = h.path("conflict.kdbx");
    let created = h.ok("create_vault", json!({"path":path,"password":PASSWORD,"name":"База"}));
    let id = created["vault"]["id"].as_str().unwrap();
    h.ok(
        "create_entry",
        json!({"vaultId":id,"groupId":created["root"]["id"],"input":entry_input("Общая", "local-secret")}),
    );
    h.ok("save_vault", json!({"id":id,"allowUpgrade":false}));
    let linked = h.ok("sync_link", json!({"vaultId":id}));
    let remote_id = linked["remoteId"].as_str().unwrap();
    let login = SyncClient::new(&h.base_url, None)
        .unwrap()
        .login(&email, ACCOUNT_PASSWORD.as_bytes())
        .await
        .unwrap();
    let second = SyncClient::new(&h.base_url, login.tokens.device_token).unwrap();
    let mut remote = passmanager_lib::vault::open_file(&path, PASSWORD).unwrap();
    let shared_id = remote.db.iter_all_entries().next().unwrap().id();
    remote
        .db
        .entry_mut(shared_id)
        .unwrap()
        .set_protected("Password", "remote-secret");
    remote
        .db
        .root_mut()
        .add_entry()
        .set_unprotected("Title", "Облачная запись");
    remote.db.root_mut().add_entry().set_protected("Title", "secret-title");
    let mut remote_bytes = vec![];
    remote.db.save(&mut remote_bytes, remote.key.database_key()).unwrap();
    assert!(matches!(
        second
            .upload(remote_id, remote_bytes.clone(), IfMatch::Revision(1))
            .await
            .unwrap(),
        PushOutcome::Created(_)
    ));
    h.ok("create_entry", json!({"vaultId":id,"groupId":created["root"]["id"],"input":entry_input("Локальная запись", "local-only-secret")}));
    h.ok("save_vault", json!({"id":id,"allowUpgrade":false}));
    let local_bytes = fs::read(&path).unwrap();
    h.ok("lock_vault", json!({"id":id}));
    let pending = h.ok("sync_now", json!({"vaultId":id}));
    assert_eq!(pending["lastAction"], "keptBoth");
    let request = json!({"vaultId":id,"remoteId":remote_id,"revision":2});
    let locked = h.ok("sync_conflict_preview", request.clone());
    assert!(locked["reason"].is_string());
    assert_eq!(locked["changes"], json!([]));
    h.ok("unlock_vault", json!({"id":id,"password":PASSWORD}));
    assert_eq!(
        h.err("sync_keep_both", json!({"vaultId":id,"token":locked["token"]}))["code"],
        "stale"
    );
    let preview = h.ok("sync_conflict_preview", request.clone());
    assert_eq!(preview["reason"], Value::Null);
    assert_eq!(preview["localSize"], local_bytes.len());
    assert_eq!(preview["remoteSize"], remote_bytes.len());
    assert!(preview["localModified"].is_string());
    assert_eq!(preview["total"], 4);
    let encoded = preview.to_string();
    for secret in [
        "local-secret",
        "remote-secret",
        "local-only-secret",
        "secret-title",
        "master-password",
    ] {
        assert!(!encoded.contains(secret));
    }
    let old_copy_path = PathBuf::from(preview["copyPath"].as_str().unwrap());
    fs::write(&old_copy_path, b"user edited copy").unwrap();
    assert_eq!(
        h.err(
            "sync_resolve",
            json!({"vaultId":id,"useRemote":true,"token":preview["token"]})
        )["code"],
        "stale"
    );
    assert_eq!(fs::read(&path).unwrap(), local_bytes);
    let restored = h.ok("sync_conflict_preview", request.clone());
    let copy_path = PathBuf::from(restored["copyPath"].as_str().unwrap());
    assert_ne!(copy_path, old_copy_path);
    assert_eq!(fs::read(&copy_path).unwrap(), remote_bytes);
    assert_eq!(fs::read(&old_copy_path).unwrap(), b"user edited copy");
    // Токен нельзя использовать даже после возвращения в прежний аккаунт.
    h.ok("sync_logout", json!({}));
    h.ok("sync_login", json!({"email":email,"password":ACCOUNT_PASSWORD}));
    assert_eq!(
        h.err("sync_keep_both", json!({"vaultId":id,"token":restored["token"]}))["code"],
        "stale"
    );
    h.ok("add_vault", json!({"path":copy_path}));
    let ready = h.ok("sync_conflict_preview", request);
    let kept = h.ok("sync_keep_both", json!({"vaultId":id,"token":ready["token"]}));
    assert_eq!(kept["vaultId"], copy_path.to_string_lossy().as_ref());
    assert_eq!(kept["remoteId"], remote_id);
    assert_eq!(kept["revision"], 2);
    assert!(kept["conflictCopy"].is_null());
    assert_eq!(kept["localChanged"], false);
    let current = h.ok("sync_config", json!({}));
    assert_eq!(current["vaults"].as_array().unwrap().len(), 1);
    assert_eq!(current["vaults"][0]["vaultId"], kept["vaultId"]);
    assert_eq!(h.ok("list_vaults", json!({})).as_array().unwrap().len(), 2);
    assert_eq!(fs::read(&path).unwrap(), local_bytes);
    assert_eq!(fs::read(&copy_path).unwrap(), remote_bytes);
    assert_eq!(second.get_vault(remote_id).await.unwrap().revision, 2);
    assert_eq!(second.download(remote_id, None).await.unwrap().1, remote_bytes);
}

#[tokio::test(flavor = "multi_thread")]
async fn conflict_choice_rejects_bad_local_file_and_rechecks_remote_revision() {
    use passmanager_lib::sync::client::{IfMatch, PushOutcome, SyncClient};
    use std::fs;

    let h = harness().await;
    h.ok("sync_set_server", json!({"url":h.base_url}));
    let email = format!("{}@example.com", uuid::Uuid::new_v4().simple());
    h.ok("sync_register", json!({"email":email,"password":ACCOUNT_PASSWORD}));
    let login = SyncClient::new(&h.base_url, None)
        .unwrap()
        .login(&email, ACCOUNT_PASSWORD.as_bytes())
        .await
        .unwrap();
    let second = SyncClient::new(&h.base_url, login.tokens.device_token).unwrap();
    for use_remote in [false, true] {
        let path = h.path(&format!("choice-{use_remote}.kdbx"));
        let created = h.ok("create_vault", json!({"path":path,"password":PASSWORD,"name":"База"}));
        let id = created["vault"]["id"].as_str().unwrap();
        let linked = h.ok("sync_link", json!({"vaultId":id}));
        let remote_id = linked["remoteId"].as_str().unwrap();
        let (_, remote_bytes) = passmanager_lib::vault::create_database("Удалённая", "different-key").unwrap();
        assert!(matches!(
            second
                .upload(remote_id, remote_bytes.clone(), IfMatch::Revision(1))
                .await
                .unwrap(),
            PushOutcome::Created(_)
        ));
        h.ok(
            "create_entry",
            json!({"vaultId":id,"groupId":created["root"]["id"],"input":entry_input("Локальная", "secret")}),
        );
        h.ok("save_vault", json!({"id":id,"allowUpgrade":false}));
        let before = fs::read(&path).unwrap();
        h.ok("lock_vault", json!({"id":id}));
        assert_eq!(h.ok("sync_now", json!({"vaultId":id}))["lastAction"], "keptBoth");
        let request = json!({"vaultId":id,"remoteId":remote_id,"revision":2});
        fs::write(&path, &before[..12]).unwrap();
        let corrupt = h.ok("sync_conflict_preview", request.clone());
        assert_eq!(
            h.err(
                "sync_resolve",
                json!({"vaultId":id,"useRemote":false,"token":corrupt["token"]})
            )["code"],
            "sync_integrity"
        );
        assert_eq!(second.get_vault(remote_id).await.unwrap().revision, 2);
        assert_eq!(second.download(remote_id, None).await.unwrap().1, remote_bytes);
        if !use_remote {
            fs::write(&path, &before).unwrap();
            h.ok("unlock_vault", json!({"id":id,"password":PASSWORD}));
        }
        let ready = h.ok("sync_conflict_preview", request);
        assert!(ready["reason"].is_string());
        let (_, new_bytes) = passmanager_lib::vault::create_database("Версия 3", "different-key").unwrap();
        assert!(matches!(
            second
                .upload(remote_id, new_bytes.clone(), IfMatch::Revision(2))
                .await
                .unwrap(),
            PushOutcome::Created(_)
        ));
        let pending = h.ok(
            "sync_resolve",
            json!({"vaultId":id,"useRemote":use_remote,"token":ready["token"]}),
        );
        assert_eq!(pending["revision"], 3);
        assert_eq!(pending["lastAction"], "keptBoth");
        assert_eq!(second.get_vault(remote_id).await.unwrap().revision, 3);
        let newer = h.ok(
            "sync_conflict_preview",
            json!({"vaultId":id,"remoteId":remote_id,"revision":3}),
        );
        let resolved = h.ok(
            "sync_resolve",
            json!({"vaultId":id,"useRemote":use_remote,"token":newer["token"]}),
        );
        assert!(resolved["conflictCopy"].is_null());
        if use_remote {
            assert_eq!(resolved["lastAction"], "pulled");
            assert_eq!(resolved["revision"], 3);
            assert_eq!(fs::read(&path).unwrap(), new_bytes);
        } else {
            assert_eq!(resolved["lastAction"], "pushed");
            assert_eq!(resolved["revision"], 4);
            assert_eq!(fs::read(&path).unwrap(), before);
            assert_eq!(second.download(remote_id, None).await.unwrap().1, before);
        }
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn conflict_with_invalid_cloud_file_allows_only_the_valid_local_version() {
    use passmanager_lib::sync::client::{IfMatch, PushOutcome, SyncClient};
    let h = harness().await;
    h.ok("sync_set_server", json!({"url":h.base_url}));
    let email = format!("{}@example.com", uuid::Uuid::new_v4().simple());
    h.ok("sync_register", json!({"email":email,"password":ACCOUNT_PASSWORD}));
    let path = h.path("bad-remote.kdbx");
    let created = h.ok("create_vault", json!({"path":path,"password":PASSWORD,"name":"База"}));
    let id = created["vault"]["id"].as_str().unwrap();
    let linked = h.ok("sync_link", json!({"vaultId":id}));
    let remote_id = linked["remoteId"].as_str().unwrap();
    let login = SyncClient::new(&h.base_url, None)
        .unwrap()
        .login(&email, ACCOUNT_PASSWORD.as_bytes())
        .await
        .unwrap();
    let second = SyncClient::new(&h.base_url, login.tokens.device_token).unwrap();
    assert!(matches!(
        second
            .upload(
                remote_id,
                std::fs::read(&path).unwrap()[..12].to_vec(),
                IfMatch::Revision(1)
            )
            .await
            .unwrap(),
        PushOutcome::Created(_)
    ));
    h.ok(
        "create_entry",
        json!({"vaultId":id,"groupId":created["root"]["id"],"input":entry_input("Локальная", "secret")}),
    );
    h.ok("save_vault", json!({"id":id,"allowUpgrade":false}));
    let before = std::fs::read(&path).unwrap();
    h.ok("lock_vault", json!({"id":id}));
    assert_eq!(h.ok("sync_now", json!({"vaultId":id}))["lastAction"], "keptBoth");
    let request = json!({"vaultId":id,"remoteId":remote_id,"revision":2});
    let preview = h.ok("sync_conflict_preview", request.clone());
    assert!(preview["reason"].as_str().unwrap().contains("KDBX"));
    assert_eq!(preview["localValid"], true);
    assert_eq!(preview["remoteValid"], false);
    assert_eq!(
        h.err("sync_keep_both", json!({"vaultId":id,"token":preview["token"]}))["code"],
        "sync_integrity"
    );
    let preview = h.ok("sync_conflict_preview", request.clone());
    assert_eq!(
        h.err(
            "sync_resolve",
            json!({"vaultId":id,"useRemote":true,"token":preview["token"]})
        )["code"],
        "sync_integrity"
    );
    assert_eq!(std::fs::read(&path).unwrap(), before);
    let preview = h.ok("sync_conflict_preview", request);
    assert_eq!(
        h.ok(
            "sync_resolve",
            json!({"vaultId":id,"useRemote":false,"token":preview["token"]})
        )["lastAction"],
        "pushed"
    );
    assert_eq!(second.download(remote_id, None).await.unwrap().1, before);
}

#[tokio::test(flavor = "multi_thread")]
async fn keep_both_is_local_and_rolls_back_if_binding_cannot_be_saved() {
    use passmanager_lib::sync::{
        sha256_hex,
        state::{Account, VaultSync},
    };
    use std::fs;

    let dir = tempfile::tempdir().unwrap();
    let original = dir.path().join("original.kdbx");
    let copy = dir.path().join("copy.kdbx");
    let sync_path = dir.path().join("sync.json");
    let store_path = dir.path().join("vaults.json");
    let (_, local_bytes) = passmanager_lib::vault::create_database("Original", PASSWORD).unwrap();
    let (_, cloud_bytes) = passmanager_lib::vault::create_database("Copy", PASSWORD).unwrap();
    fs::write(&original, &local_bytes).unwrap();
    fs::write(&copy, &cloud_bytes).unwrap();
    let mut registry = Registry::default();
    let id = registry.add(&original).unwrap().id;
    let copy = fs::canonicalize(copy).unwrap();
    let state = AppState::with_paths(registry, Some(store_path.clone()), Some(sync_path.clone()));
    {
        let mut sync = state.sync();
        sync.server_url = Some("http://127.0.0.1:1".into());
        sync.account = Some(Account {
            user_id: "user".into(),
            email: "offline@example.com".into(),
            device_id: "device".into(),
        });
        sync.vaults.insert(
            id.clone(),
            VaultSync {
                vault_id: "remote".into(),
                base_revision: 10,
                synced_sha256: sha256_hex(&cloud_bytes),
                conflict_copy: Some(copy.to_string_lossy().to_string()),
                ..VaultSync::default()
            },
        );
        state.persist_sync(&sync).unwrap();
    }
    let webview = mock_webview(state);
    let h = Harness {
        webview,
        base_url: "".into(),
        _server_dir: tempfile::tempdir().unwrap(),
        work_dir: dir,
    };
    let request = json!({"vaultId":id,"remoteId":"remote","revision":10});
    let preview = h.ok("sync_conflict_preview", request.clone());
    // Создаём препятствие для записи состояния, при этом файл реестра доступен.
    fs::remove_file(&sync_path).unwrap();
    fs::create_dir(&sync_path).unwrap();
    h.err("sync_keep_both", json!({"vaultId":id,"token":preview["token"]}));
    assert_eq!(h.ok("list_vaults", json!({})).as_array().unwrap().len(), 1);
    assert_eq!(
        passmanager_lib::store::load(&store_path),
        vec![fs::canonicalize(&original).unwrap()]
    );
    assert_eq!(h.ok("sync_config", json!({}))["vaults"][0]["vaultId"], id);
    fs::remove_dir(&sync_path).unwrap();
    let preview = h.ok("sync_conflict_preview", request);
    let kept = h.ok("sync_keep_both", json!({"vaultId":id,"token":preview["token"]}));
    assert_eq!(kept["vaultId"], copy.to_string_lossy().as_ref());
    assert_eq!(kept["revision"], 10);
    assert_eq!(fs::read(&original).unwrap(), local_bytes);
    assert_eq!(fs::read(&copy).unwrap(), cloud_bytes);
    let saved = passmanager_lib::sync::state::SyncState::load(&sync_path);
    assert_eq!(saved.vaults.len(), 1);
    assert!(
        saved
            .vaults
            .get(copy.to_string_lossy().as_ref())
            .unwrap()
            .conflict_copy
            .is_none()
    );
    assert!(passmanager_lib::store::load(&store_path).contains(&copy));
}

#[test]
fn keychain_prompts_only_on_explicit_unlock_and_does_not_loop_after_cancel() {
    use passmanager_lib::error::{AppError, AppResult};
    use passmanager_lib::sync::credentials::{CredentialStore, Interaction};
    use passmanager_lib::sync::state::{Account, VaultSync};
    use std::sync::{Arc, Mutex};

    #[derive(Default)]
    struct LockedStore(Mutex<Vec<(String, bool)>>);
    impl CredentialStore for LockedStore {
        fn get(&self, key: &str, interaction: Interaction) -> AppResult<Option<String>> {
            let mut reads = self.0.lock().unwrap();
            reads.push((key.into(), interaction == Interaction::UserInitiated));
            if interaction == Interaction::Silent {
                return Err(AppError::new("keyring_locked", "Требуется разрешение"));
            }
            if reads.len() == 2 {
                return Err(AppError::new("keyring", "Отменено"));
            }
            assert!(!key.starts_with("server_public_key"));
            Ok(Some("dGVzdA==".into()))
        }

        fn set(&self, _: &str, _: &str) -> AppResult<()> {
            panic!("Чтение сеанса не меняет ключи");
        }

        fn delete(&self, _: &str) {
            panic!("Отмена не удаляет ключи");
        }
    }

    let store = Arc::new(LockedStore::default());
    let state = AppState::with_credentials(Registry::default(), None, None, store.clone());
    let url = "https://example.invalid";
    {
        let mut sync = state.sync();
        sync.server_url = Some(url.into());
        sync.account = Some(Account {
            user_id: "one".into(),
            device_id: "device".into(),
            email: "one@example.invalid".into(),
        });
    }
    let h = Harness {
        webview: mock_webview(state),
        base_url: url.into(),
        _server_dir: tempfile::tempdir().unwrap(),
        work_dir: tempfile::tempdir().unwrap(),
    };
    let args = json!({"userId":"one","serverUrl":url});
    assert_eq!(h.ok("sync_check_updates", args.clone()), json!([]));
    let state = h.webview.state::<AppState>();
    state.sync().vaults.insert("local".into(), VaultSync::default());
    assert_eq!(
        h.err("sync_unlock", json!({"userId":"other","serverUrl":url}))["code"],
        "sync_not_logged_in"
    );
    assert!(store.0.lock().unwrap().is_empty());
    let focus = || assert_eq!(h.err("sync_check_updates", args.clone())["code"], "keyring_locked");
    focus();
    focus();
    for cmd in ["sync_remote_vaults", "sync_devices", "sync_account"] {
        assert_eq!(h.err(cmd, json!({}))["code"], "keyring_locked");
    }
    assert_eq!(
        store.0.lock().unwrap().as_slice(),
        &[(format!("device_token|{url}"), false)]
    );
    assert_eq!(h.err("sync_unlock", args.clone())["code"], "keyring");
    focus();
    focus();
    assert_eq!(store.0.lock().unwrap().len(), 2);

    assert_eq!(h.ok("sync_unlock", args.clone()), Value::Null);
    assert_eq!(h.ok("sync_unlock", args.clone()), Value::Null);
    let reads = store.0.lock().unwrap().clone();
    assert_eq!(reads.len(), 4);
    assert_eq!(reads[2], (format!("device_token|{url}"), true));
    assert_eq!(reads[3], (format!("export_key|{url}"), true));
    state.sync().account.as_mut().unwrap().device_id = "new-device".into();
    focus();
    assert_eq!(store.0.lock().unwrap().len(), 5);
}
