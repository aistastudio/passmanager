//! Сквозная проверка команд синхронизации через настоящий IPC: аккаунт, привязка,
//! отправка, устройства, выход. Команды работают против живого сервера.
//!
//! Нужна отдельная тестовая PostgreSQL, см. server/README.md.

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
                url: "tauri://localhost".parse().expect("url"),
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

    let app = passmanager_lib::with_handlers(mock_builder())
        .manage(AppState::with_paths(
            Registry::default(),
            Some(app_dir.join("vaults.json")),
            Some(app_dir.join("sync.json")),
        ))
        .build(tauri::generate_context!())
        .expect("приложение собирается");
    let webview = match app.get_webview_window("main") {
        Some(window) => window,
        None => WebviewWindowBuilder::new(&app, "main", Default::default())
            .build()
            .expect("окно создаётся"),
    };

    Harness {
        webview,
        base_url: format!("http://{address}"),
        _server_dir: server_dir,
        work_dir,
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
    h.ok("sync_download", args.clone());
    h.err("sync_download", args);
    assert_eq!(std::fs::read(copy).unwrap(), std::fs::read(path).unwrap());
    h.ok("sync_logout", json!({}));
    h.ok("sync_register", account());
    assert_eq!(h.ok("sync_config", json!({}))["vaults"], json!([]));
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
