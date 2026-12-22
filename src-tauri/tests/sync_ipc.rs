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
