//! Проверка слоя команд через настоящий IPC: имена команд, имена аргументов
//! (camelCase во фронтенде → snake_case в Rust) и формат ответов (camelCase JSON).

use std::path::Path;

use serde_json::{json, Value};
use tauri::ipc::{CallbackFn, InvokeBody};
use tauri::test::{mock_builder, MockRuntime, INVOKE_KEY};
use tauri::webview::InvokeRequest;
use tauri::{Manager, WebviewWindow, WebviewWindowBuilder};

use passmanager_lib::vault::Registry;
use passmanager_lib::AppState;

fn setup() -> WebviewWindow<MockRuntime> {
    // Настоящий контекст (а не mock_context): в нём есть ACL из capabilities и манифест
    // команд, сгенерированный tauri-build, поэтому проверяются и права доступа.
    let app = passmanager_lib::with_handlers(mock_builder())
        .manage(AppState::new(Registry::default(), None))
        .build(tauri::generate_context!())
        .expect("приложение собирается");
    match app.get_webview_window("main") {
        Some(window) => window,
        None => WebviewWindowBuilder::new(&app, "main", Default::default())
            .build()
            .expect("окно создаётся"),
    }
}

fn call(webview: &WebviewWindow<MockRuntime>, cmd: &str, args: Value) -> Result<Value, Value> {
    tauri::test::get_ipc_response(
        webview,
        InvokeRequest {
            cmd: cmd.into(),
            callback: CallbackFn(0),
            error: CallbackFn(1),
            // Локальный origin приложения на macOS/Linux; с него команды разрешены без ACL-манифеста.
            url: "tauri://localhost".parse().expect("url"),
            body: InvokeBody::Json(args),
            headers: Default::default(),
            invoke_key: INVOKE_KEY.to_string(),
        },
    )
    .map(|body| body.deserialize::<Value>().expect("json"))
}

/// Перетаскивание окна за заголовок использует data-tauri-drag-region, который
/// вызывает plugin:window|start_dragging — для него нужно отдельное разрешение.
#[test]
fn window_dragging_is_allowed_by_acl() {
    let webview = setup();
    let response = call(&webview, "plugin:window|start_dragging", json!({}));
    assert!(
        response.is_ok(),
        "перетаскивание окна должно быть разрешено, получено: {response:?}"
    );
}

#[test]
fn commands_work_over_ipc() {
    let webview = setup();
    let fixture = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/keepassxc31.kdbx");

    assert_eq!(call(&webview, "list_vaults", json!({})).expect("list"), json!([]));

    let added = call(&webview, "add_vault", json!({ "path": fixture })).expect("add");
    assert_eq!(added["format"], "KDBX3.1");
    assert_eq!(added["canSave"], false);
    assert_eq!(added["locked"], true);
    assert_eq!(added["needsUpgrade"], false);
    let id = added["id"].as_str().expect("id").to_string();

    let error = call(&webview, "unlock_vault", json!({ "id": id, "password": "nope" })).expect_err("ошибка");
    assert_eq!(error["code"], "wrong_password");

    let snapshot = call(&webview, "unlock_vault", json!({ "id": id, "password": "test" })).expect("unlock");
    assert_eq!(snapshot["vault"]["locked"], false);
    assert_eq!(snapshot["vault"]["entryCount"], 5);

    let entries = snapshot["entries"].as_array().expect("entries");
    assert_eq!(entries.len(), 5);
    let github = entries
        .iter()
        .find(|entry| entry["title"] == "GitHub")
        .expect("GitHub");
    assert_eq!(github["attachmentCount"], 1);
    assert_eq!(github["hasTotp"], false);
    assert_eq!(github["groupPath"], json!(["Work"]));
    let entry_id = github["id"].as_str().expect("entry id").to_string();

    let detail = call(
        &webview,
        "entry_detail",
        json!({ "vaultId": id, "entryId": entry_id }),
    )
    .expect("detail");
    assert_eq!(detail["password"], "hunter2");
    assert_eq!(detail["attachments"][0]["name"], "hello.txt");
    assert_eq!(detail["customFields"], json!([]));

    let hits = call(&webview, "search_entries", json!({ "query": "octocat" })).expect("search");
    assert_eq!(hits.as_array().expect("hits").len(), 1);
    assert_eq!(hits[0]["vaultName"], "keepassxc31");

    let error = call(&webview, "save_vault", json!({ "id": id, "allowUpgrade": false })).expect_err("ошибка");
    assert_eq!(error["code"], "read_only");

    let password = call(
        &webview,
        "generate_password",
        json!({
            "options": {
                "length": 24,
                "uppercase": true,
                "lowercase": true,
                "digits": true,
                "symbols": true,
                "excludeAmbiguous": true
            }
        }),
    )
    .expect("password");
    assert_eq!(password.as_str().expect("строка").len(), 24);

    let created = call(
        &webview,
        "create_entry",
        json!({
            "vaultId": id,
            "groupId": snapshot["root"]["id"],
            "input": {
                "title": "IPC",
                "username": "user",
                "password": "pw",
                "url": "",
                "notes": "",
                "kind": "card",
                "totp": "JBSWY3DPEHPK3PXP",
                "tags": ["ipc"],
                "customFields": [{ "key": "PIN", "value": "1", "protected": true }]
            }
        }),
    )
    .expect("create");
    assert_eq!(created["title"], "IPC");
    assert_eq!(created["kind"], "card");
    assert_eq!(created["customFields"][0]["protected"], true);
    assert!(created["totp"].as_str().expect("totp").starts_with("otpauth://"));

    let code = call(
        &webview,
        "totp_code",
        json!({ "vaultId": id, "entryId": created["id"] }),
    )
    .expect("totp");
    assert_eq!(code["code"].as_str().expect("code").len(), 6);
    assert!(code["period"].as_u64().expect("period") > 0);

    let group = call(
        &webview,
        "create_group",
        json!({ "vaultId": id, "parentId": snapshot["root"]["id"], "name": "Из IPC" }),
    )
    .expect("group");
    assert!(
        group["root"]["children"]
            .as_array()
            .expect("children")
            .iter()
            .any(|child| child["name"] == "Из IPC")
    );

    // Генератор кода по секрету и генератор нового секрета.
    let manual = call(&webview, "totp_from_secret", json!({ "secret": "JBSWY3DPEHPK3PXP" })).expect("totp");
    assert_eq!(manual["code"].as_str().expect("code").len(), 6);
    let error = call(&webview, "totp_from_secret", json!({ "secret": "не секрет" })).expect_err("ошибка");
    assert_eq!(error["code"], "invalid_input");
    let secret = call(&webview, "generate_totp_secret", json!({})).expect("secret");
    assert_eq!(secret.as_str().expect("строка").len(), 32);

    // Создание новой базы: файл появляется, повторное создание по тому же пути отклоняется.
    let dir = std::env::temp_dir().join(format!("passmanager-ipc-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&dir).expect("temp dir");
    let new_path = dir.join("created.kdbx");
    let created = call(
        &webview,
        "create_vault",
        json!({ "path": new_path, "password": "pass-1234", "name": "Новая" }),
    )
    .expect("create");
    assert_eq!(created["vault"]["format"], "KDBX4.1");
    assert_eq!(created["vault"]["locked"], false);
    assert_eq!(created["entries"].as_array().expect("entries").len(), 0);
    assert!(new_path.exists());

    let error = call(
        &webview,
        "create_vault",
        json!({ "path": new_path, "password": "pass-1234", "name": "Новая" }),
    )
    .expect_err("ошибка");
    assert_eq!(error["code"], "invalid_input");
    let _ = std::fs::remove_dir_all(&dir);

    let locked = call(&webview, "lock_vault", json!({ "id": id })).expect("lock");
    assert_eq!(locked["locked"], true);

    let error = call(&webview, "vault_snapshot", json!({ "id": id })).expect_err("ошибка");
    assert_eq!(error["code"], "locked");
}
