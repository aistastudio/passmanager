//! Сквозная проверка команд синхронизации через настоящий IPC: команды приложения
//! работают против живого сервера, как в собранном приложении.
//!
//! Нужен Postgres: `docker compose up -d postgres`.

use std::path::{Path, PathBuf};

use serde_json::{Value, json};
use tauri::ipc::{CallbackFn, InvokeBody};
use tauri::test::{mock_builder, MockRuntime, INVOKE_KEY};
use tauri::webview::InvokeRequest;
use tauri::{Manager, WebviewWindow, WebviewWindowBuilder};

use passmanager_lib::vault::Registry;
use passmanager_lib::AppState;
use passmanager_sync_server::config::{BlobBackend, Config};
use passmanager_sync_server::{AppState as ServerState, db, serve, storage::BlobStore};
use tempfile::TempDir;

const TOKEN: &str = "test-shared-token-0123456789";
const PASSWORD: &str = "мастер-пароль";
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
        self.call(cmd, args).unwrap_or_else(|error| panic!("{cmd} вернул ошибку: {error}"))
    }

    fn err(&self, cmd: &str, args: Value) -> Value {
        self.call(cmd, args).expect_err("ожидалась ошибка")
    }

    fn titles(&self, vault_id: &str) -> Vec<String> {
        let snapshot = self.ok("vault_snapshot", json!({ "id": vault_id }));
        let mut titles: Vec<String> = snapshot["entries"]
            .as_array()
            .expect("entries")
            .iter()
            .map(|entry| entry["title"].as_str().unwrap_or_default().to_string())
            .collect();
        titles.sort();
        titles
    }

    fn root_group(&self, vault_id: &str) -> String {
        self.ok("vault_snapshot", json!({ "id": vault_id }))["root"]["id"]
            .as_str()
            .expect("root")
            .to_string()
    }
}

async fn harness() -> Harness {
    let url = std::env::var("DATABASE_URL").unwrap_or_else(|_| DEFAULT_DATABASE_URL.to_string());
    let pool = db::connect(&url)
        .await
        .expect("Postgres недоступен: запустите docker compose up -d postgres");
    db::migrate(&pool).await.expect("миграции");

    let server_dir = tempfile::tempdir().expect("папка сервера");
    let config = Config {
        bind: "127.0.0.1:0".parse().expect("адрес"),
        database_url: url,
        shared_token: TOKEN.to_string(),
        max_blob_bytes: 32 * 1024 * 1024,
        blobs: BlobBackend::Fs {
            root: server_dir.path().to_path_buf(),
        },
    };
    let state = ServerState::new(pool, BlobStore::fs(server_dir.path()), config);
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

    // Пока сервер не настроен, команды синхронизации отвечают понятной ошибкой.
    let config = h.ok("sync_config", json!({}));
    assert_eq!(config["serverUrl"], Value::Null);
    assert_eq!(config["hasToken"], false);
    assert_eq!(config["vaults"], json!([]));
    assert_eq!(
        h.err("sync_set_server", json!({ "url": "ftp://example.com", "token": TOKEN }))["code"],
        "invalid_input"
    );
    assert_eq!(
        h.err("sync_remote_vaults", json!({}))["code"],
        "sync_not_configured"
    );

    // Настройка сервера: адрес и токен проверяются на месте.
    let config = h.ok("sync_set_server", json!({ "url": h.base_url, "token": TOKEN }));
    assert_eq!(config["serverUrl"], h.base_url.as_str());
    assert_eq!(config["hasToken"], true);
    assert_eq!(
        h.err("sync_set_server", json!({ "url": h.base_url, "token": "wrong-token-value" }))["code"],
        "sync_unauthorized"
    );

    // Устройство A: новая база, запись, сохранение, привязка.
    let path_a = h.path("a.kdbx");
    let created = h.ok("create_vault", json!({ "path": path_a, "password": PASSWORD, "name": "Общая" }));
    let id_a = created["vault"]["id"].as_str().expect("id A").to_string();
    let group_a = h.root_group(&id_a);
    let entry = h.ok(
        "create_entry",
        json!({ "vaultId": id_a, "groupId": group_a, "input": entry_input("Общая", "pw-исходный") }),
    );
    let entry_id = entry["id"].as_str().expect("entry id").to_string();
    h.ok("save_vault", json!({ "id": id_a, "allowUpgrade": false }));

    let linked = h.ok("sync_link", json!({ "vaultId": id_a }));
    assert_eq!(linked["revision"], 1);
    let remote_id = linked["remoteId"].as_str().expect("remote id").to_string();

    // Устройство B: копия файла, подключение к существующей базе в облаке.
    let path_b = h.path("b.kdbx");
    std::fs::copy(&path_a, &path_b).expect("копия файла");
    let added = h.ok("add_vault", json!({ "path": path_b }));
    let id_b = added["id"].as_str().expect("id B").to_string();

    // На этапе 0 сервер общий: в списке могут быть базы других тестов.
    // Привязанные базы в списке не показываются — A уже привязана.
    let offers = |list: &Value| {
        list.as_array()
            .expect("массив")
            .iter()
            .any(|vault| vault["id"] == remote_id.as_str())
    };
    assert!(!offers(&h.ok("sync_remote_vaults", json!({}))), "привязанная база не предлагается к подключению");

    let attached = h.ok("sync_attach", json!({ "vaultId": id_b, "remoteId": remote_id }));
    assert_eq!(attached["revision"], 1);
    assert_eq!(attached["remoteId"], remote_id.as_str());
    assert!(
        !offers(&h.ok("sync_remote_vaults", json!({}))),
        "подключённая база тоже не предлагается"
    );
    // Подключение не открывает базу: она остаётся заблокированной, пока пользователь не введёт пароль.
    assert_eq!(h.err("vault_snapshot", json!({ "id": id_b }))["code"], "locked");
    h.ok("unlock_vault", json!({ "id": id_b, "password": PASSWORD }));

    // A меняет запись и отправляет; B получает.
    h.ok(
        "update_entry",
        json!({ "vaultId": id_a, "entryId": entry_id, "input": entry_input("Общая A", "pw-a") }),
    );
    h.ok("save_vault", json!({ "id": id_a, "allowUpgrade": false }));
    let pushed = h.ok("sync_now", json!({ "vaultId": id_a }));
    assert_eq!(pushed["lastAction"], "pushed");
    assert_eq!(pushed["revision"], 2);

    let pulled = h.ok("sync_now", json!({ "vaultId": id_b }));
    assert_eq!(pulled["lastAction"], "pulled");
    assert_eq!(pulled["revision"], 2);
    assert_eq!(h.titles(&id_b), vec!["Общая A"]);

    // Конфликт: B меняет ту же запись, не получая версию A, и отправляет первой.
    h.ok(
        "update_entry",
        json!({ "vaultId": id_b, "entryId": entry_id, "input": entry_input("Общая B", "pw-b") }),
    );
    h.ok("save_vault", json!({ "id": id_b, "allowUpgrade": false }));
    h.ok(
        "update_entry",
        json!({ "vaultId": id_a, "entryId": entry_id, "input": entry_input("Общая A2", "pw-a2") }),
    );
    h.ok("save_vault", json!({ "id": id_a, "allowUpgrade": false }));

    let first = h.ok("sync_now", json!({ "vaultId": id_b }));
    assert_eq!(first["lastAction"], "pushed");
    let merged = h.ok("sync_now", json!({ "vaultId": id_a }));
    assert_eq!(merged["lastAction"], "merged");
    assert_eq!(merged["revision"], 5, "ревизии: 2 — A, 3 — B, 4 — сохранённая A, 5 — слияние");
    assert!(merged["merge"]["entriesUpdated"].as_u64().expect("обновлено") >= 1);

    // Обе правки сохранились: текущая версия записи и её история в файле.
    let open = passmanager_lib::vault::open_file(Path::new(&path_a), PASSWORD).expect("файл A открывается");
    let mut passwords = Vec::new();
    for record in open.db.iter_all_entries() {
        if record.id().uuid().to_string() != entry_id {
            continue;
        }
        passwords.push(record.get("Password").unwrap_or_default().to_string());
        let versions = record.history.as_ref().map(|history| history.get_entries().len()).unwrap_or(0);
        for index in 0..versions {
            if let Some(version) = record.historical(index) {
                passwords.push(version.get("Password").unwrap_or_default().to_string());
            }
        }
    }
    assert!(passwords.contains(&"pw-a2".to_string()), "пароль A: {passwords:?}");
    assert!(passwords.contains(&"pw-b".to_string()), "пароль B не потерян: {passwords:?}");

    // B получает результат слияния, файлы совпадают.
    let pulled = h.ok("sync_now", json!({ "vaultId": id_b }));
    assert_eq!(pulled["lastAction"], "pulled");
    assert_eq!(pulled["revision"], 5);
    assert_eq!(std::fs::read(&path_a).expect("файл A"), std::fs::read(&path_b).expect("файл B"));

    // История ревизий и восстановление.
    let revisions = h.ok("sync_revisions", json!({ "vaultId": id_a }));
    assert_eq!(revisions.as_array().expect("история").len(), 5);
    let restored = h.ok("sync_restore", json!({ "vaultId": id_a, "revision": 1 }));
    assert_eq!(restored["lastAction"], "pulled");
    assert_eq!(restored["revision"], 6);
    assert_eq!(h.titles(&id_a), vec!["Общая"], "вернулась первая ревизия");

    // Отвязка: локальный файл остаётся, база в облаке удаляется.
    assert_eq!(
        h.err("sync_unlink", json!({ "vaultId": "нет-такой", "deleteRemote": false }))["code"],
        "sync_not_linked"
    );
    h.ok("sync_unlink", json!({ "vaultId": id_b, "deleteRemote": false }));
    assert_eq!(h.ok("sync_config", json!({}))["vaults"].as_array().expect("массив").len(), 1);
    assert!(Path::new(&path_b).exists(), "локальный файл B остался");

    h.ok("sync_unlink", json!({ "vaultId": id_a, "deleteRemote": true }));
    assert_eq!(h.ok("sync_config", json!({}))["vaults"], json!([]));
    assert!(Path::new(&path_a).exists(), "локальный файл A остался");
    assert!(
        !h.ok("sync_remote_vaults", json!({}))
            .as_array()
            .expect("массив")
            .iter()
            .any(|vault| vault["id"] == remote_id.as_str()),
        "база удалена из облака"
    );
}
