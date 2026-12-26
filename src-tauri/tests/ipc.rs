//! Проверка слоя команд через настоящий IPC: имена команд, имена аргументов
//! (camelCase во фронтенде → snake_case в Rust) и формат ответов (camelCase JSON).

mod support;

use std::path::Path;

use serde_json::{Value, json};
use tauri::ipc::{CallbackFn, InvokeBody};
use tauri::test::{INVOKE_KEY, MockRuntime, mock_builder};
use tauri::webview::InvokeRequest;
use tauri::{Manager, WebviewWindow, WebviewWindowBuilder};

use passmanager_lib::AppState;
use passmanager_lib::vault::Registry;

fn setup() -> WebviewWindow<MockRuntime> {
    setup_with_state(AppState::new(Registry::default(), None))
}

fn setup_with_state(state: AppState) -> WebviewWindow<MockRuntime> {
    // Настоящий контекст (а не mock_context): в нём есть ACL из capabilities и манифест
    // команд, сгенерированный tauri-build, поэтому проверяются и права доступа.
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

fn call(webview: &WebviewWindow<MockRuntime>, cmd: &str, args: Value) -> Result<Value, Value> {
    tauri::test::get_ipc_response(
        webview,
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
fn create_unlock_save_and_change_composite_vault_credentials() {
    let webview = setup();
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("vault.kdbx");
    let key_file = directory.path().join("vault.keyx");
    let generated = call(&webview, "create_key_file", json!({"path":key_file})).unwrap();
    assert_eq!(generated.as_str().unwrap(), key_file.canonicalize().unwrap().to_str().unwrap());
    let original_key = std::fs::read(&key_file).unwrap();
    assert_eq!(
        call(&webview, "create_key_file", json!({"path":key_file})).unwrap_err()["code"],
        "key_file_create"
    );
    assert_eq!(std::fs::read(&key_file).unwrap(), original_key);

    let initial = call(
        &webview,
        "create_vault",
        json!({"path":path,"password":"first","keyFile":key_file,"name":"Composite"}),
    )
    .unwrap();
    let id = initial["vault"]["id"].as_str().unwrap();
    assert_eq!(initial["vault"]["usesKeyFile"], true);
    call(&webview, "lock_vault", json!({"id":id})).unwrap();
    assert_eq!(
        call(&webview, "unlock_vault", json!({"id":id,"password":"first"})).unwrap_err()["code"],
        "wrong_password"
    );
    assert_eq!(
        call(&webview, "unlock_vault", json!({"id":id,"keyFile":path})).unwrap_err()["code"],
        "key_file_same_as_vault"
    );
    assert_eq!(
        call(&webview, "unlock_vault", json!({"id":id,"keyFile":key_file})).unwrap_err()["code"],
        "wrong_password"
    );
    call(&webview, "unlock_vault", json!({"id":id,"password":"first","keyFile":key_file})).unwrap();

    let initial_bytes = std::fs::read(&path).unwrap();
    for (password, key, expected) in [
        ("wrong", None, "wrong_password"),
        ("first", Some("first"), "credentials_unchanged"),
    ] {
        let error = call(
            &webview,
            "change_vault_credentials",
            json!({"id":id,"currentPassword":password,"currentKeyFile":key_file,"newPassword":key,"newKeyFile":key_file}),
        )
        .unwrap_err();
        assert_eq!(error["code"], expected);
        assert_eq!(std::fs::read(&path).unwrap(), initial_bytes);
    }

    call(
        &webview,
        "change_vault_credentials",
        json!({"id":id,"currentPassword":"first","currentKeyFile":key_file,"newKeyFile":key_file}),
    )
    .unwrap();
    let before_save = std::fs::read(&path).unwrap();
    call(
        &webview,
        "create_group",
        json!({"vaultId":id,"parentId":initial["root"]["id"],"name":"With key file"}),
    )
    .unwrap();
    call(&webview, "save_vault", json!({"id":id,"allowUpgrade":false})).unwrap();
    assert_ne!(std::fs::read(&path).unwrap(), before_save);
    call(&webview, "lock_vault", json!({"id":id})).unwrap();
    assert_eq!(
        call(&webview, "unlock_vault", json!({"id":id,"password":"first","keyFile":key_file})).unwrap_err()["code"],
        "wrong_password"
    );
    let reopened = call(&webview, "unlock_vault", json!({"id":id,"keyFile":key_file})).unwrap();
    assert_eq!(reopened["root"]["children"][0]["name"], "With key file");

    let rotated = call(
        &webview,
        "change_vault_credentials",
        json!({"id":id,"currentKeyFile":key_file,"newPassword":"second"}),
    )
    .unwrap();
    assert_eq!(rotated["usesKeyFile"], false);
    call(&webview, "lock_vault", json!({"id":id})).unwrap();
    assert_eq!(
        call(&webview, "unlock_vault", json!({"id":id,"keyFile":key_file})).unwrap_err()["code"],
        "wrong_password"
    );
    call(&webview, "unlock_vault", json!({"id":id,"password":"second"})).unwrap();
}

#[test]
fn new_key_files_cannot_depend_on_managed_paths_or_vault_bytes() {
    let directory = tempfile::tempdir().unwrap();
    let recovery = directory.path().join("recovery");
    let webview = setup_with_state(AppState::new(Registry::with_recovery(recovery.clone()), None));
    let original = directory.path().join("vault.kdbx");
    let created = call(&webview, "create_vault", json!({"path":original,"password":"first","name":"Original"})).unwrap();
    let id = created["vault"]["id"].as_str().unwrap();
    let bytes = std::fs::read(&original).unwrap();
    let backup_dir = directory.path().join(".passmanager-backups").join("vault.kdbx");
    std::fs::create_dir_all(&backup_dir).unwrap();
    std::fs::create_dir_all(&recovery).unwrap();
    let backup = backup_dir.join("managed-source");
    let draft = recovery.join("managed-draft");
    std::fs::write(&backup, [13; 32]).unwrap();
    std::fs::write(&draft, [14; 32]).unwrap();
    let other_db = directory.path().join("db-as-key.bin");
    std::fs::write(&other_db, &bytes).unwrap();

    for (key, expected) in [
        (&backup, "key_file_managed"),
        (&draft, "key_file_managed"),
        (&other_db, "key_file_database"),
    ] {
        let error = call(
            &webview,
            "change_vault_credentials",
            json!({"id":id,"currentPassword":"first","newKeyFile":key}),
        )
        .unwrap_err();
        assert_eq!(error["code"], expected);
        assert_eq!(std::fs::read(&original).unwrap(), bytes);
    }
    let new_vault = directory.path().join("new.kdbx");
    let error = call(&webview, "create_vault", json!({"path":new_vault,"keyFile":backup,"name":"New"})).unwrap_err();
    assert_eq!(error["code"], "key_file_managed");
    assert!(!new_vault.exists());
    let managed_destination = recovery.join("new.keyx");
    assert_eq!(
        call(&webview, "create_key_file", json!({"path":managed_destination})).unwrap_err()["code"],
        "key_file_managed"
    );
    #[cfg(unix)]
    {
        let alias = directory.path().join("alias");
        std::os::unix::fs::symlink(&backup_dir, &alias).unwrap();
        let aliased_key = alias.join(backup.file_name().unwrap());
        assert_eq!(
            call(&webview, "change_vault_credentials", json!({"id":id,"currentPassword":"first","newKeyFile":aliased_key}))
                .unwrap_err()["code"],
            "key_file_managed"
        );
        assert_eq!(
            call(&webview, "create_key_file", json!({"path":alias.join("new.keyx")})).unwrap_err()["code"],
            "key_file_managed"
        );
    }
    std::fs::remove_file(&original).unwrap();
    let error = call(&webview, "create_key_file", json!({"path":original})).unwrap_err();
    assert_eq!(error["code"], "key_file_same_as_vault");
    assert!(!original.exists());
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
    let github = entries.iter().find(|entry| entry["title"] == "GitHub").expect("GitHub");
    assert_eq!(github["attachmentCount"], 1);
    assert_eq!(github["hasTotp"], false);
    assert_eq!(github["groupPath"], json!(["Work"]));
    let entry_id = github["id"].as_str().expect("entry id").to_string();

    let detail = call(&webview, "entry_detail", json!({ "vaultId": id, "entryId": entry_id })).expect("detail");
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

    let locked = call(&webview, "lock_vault", json!({ "id": id, "discardChanges": true })).expect("lock");
    assert_eq!(locked["locked"], true);

    let error = call(&webview, "vault_snapshot", json!({ "id": id })).expect_err("ошибка");
    assert_eq!(error["code"], "locked");
}

#[test]
fn rejected_changes_leave_entry_history_group_and_dirty_flag_intact() {
    let ui = setup();
    let dir = tempfile::tempdir().unwrap();
    let snap = call(
        &ui,
        "create_vault",
        json!({"path":dir.path().join("vault.kdbx"),"password":"sample password","name":"test"}),
    )
    .unwrap();
    let id = &snap["vault"]["id"];
    let mut args = json!({"vaultId":id, "groupId":snap["root"]["id"],"input":{"title":"initial","password":"one","totp":"JBSWY3DPEHPK3PXP"}});
    let entry = call(&ui, "create_entry", args.clone()).unwrap();
    call(&ui, "save_vault", json!({"id":id,"allowUpgrade":false})).unwrap();
    let snapshot = || call(&ui, "vault_snapshot", json!({"id":id})).unwrap();
    let before = snapshot();
    args["input"] = json!({"title":"rejected","password":"two","totp":"otpauth://totp/missing"});
    assert!(call(&ui, "create_entry", args.clone()).is_err());
    args["entryId"] = entry["id"].clone();
    assert!(call(&ui, "update_entry", args.clone()).is_err());
    args["input"]["totp"] = Value::Null;
    args["groupId"] = json!(uuid::Uuid::new_v4().to_string());
    assert!(call(&ui, "update_entry", args.clone()).is_err());
    assert_eq!(snapshot(), before);
    assert_eq!(call(&ui, "entry_detail", args).unwrap(), entry);
}

#[test]
fn idle_lock_seals_dirty_vault_and_unsent_editor_until_reauthentication() {
    let ui = setup();
    let dir = tempfile::tempdir().unwrap();
    let create = |name: &str| {
        call(
            &ui,
            "create_vault",
            json!({"path":dir.path().join(name),"password":"sample password","name":name}),
        )
        .unwrap()
    };
    let a = create("a.kdbx");
    let b = create("b.kdbx");
    let id = &a["vault"]["id"];
    let other = &b["vault"]["id"];
    let disk = std::fs::read(id.as_str().unwrap()).unwrap();
    call(
        &ui,
        "create_entry",
        json!({"vaultId":id,"groupId":a["root"]["id"],"input":{"title":"pending"}}),
    )
    .unwrap();
    let locked = call(&ui, "idle_lock", json!({"editorId":other,"editor":"unsent"})).unwrap();
    assert!(locked.as_array().unwrap().iter().all(|v| v["locked"] == true));
    for vault in [id, other] {
        assert!(call(&ui, "vault_snapshot", json!({"id":vault})).is_err());
        assert!(call(&ui, "unlock_vault", json!({"id":vault,"password":"wrong"})).is_err());
    }
    let unlock = |vault: &Value| call(&ui, "unlock_vault", json!({"id":vault,"password":"sample password"})).unwrap();
    let restored = unlock(id);
    assert_eq!(restored["vault"]["dirty"], true);
    assert_eq!(restored["entries"][0]["title"], "pending");
    let edit = unlock(other);
    assert_eq!(edit["editorDraft"], "unsent");
    assert_eq!(edit["entries"], json!([]));
    assert_eq!(edit["vault"]["dirty"], false);
    assert_eq!(disk, std::fs::read(id.as_str().unwrap()).unwrap());
}

#[test]
fn concurrent_external_save_is_not_overwritten() {
    let ui = setup();
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("vault.kdbx");
    let a = call(
        &ui,
        "create_vault",
        json!({"path":path,"password":"sample password","name":"base"}),
    )
    .unwrap();
    let id = &a["vault"]["id"];
    let (_, external) = passmanager_lib::vault::create_database("external", "sample password").unwrap();
    std::fs::write(&path, &external).unwrap();
    call(
        &ui,
        "create_entry",
        json!({"vaultId":id,"groupId":a["root"]["id"],"input":{"title":"local"}}),
    )
    .unwrap();
    let error = call(&ui, "save_vault", json!({"id":id,"allowUpgrade":false})).unwrap_err();
    assert_eq!(error["code"], "external_change");
    assert_eq!(std::fs::read(&path).unwrap(), external);
    let another = dir.path().join("existing.kdbx");
    std::fs::write(&another, &external).unwrap();
    assert!(call(&ui, "save_vault_as", json!({"id":id,"path":another})).is_err());
    assert_eq!(std::fs::read(&another).unwrap(), external);
    let copy = dir.path().join("recovered.kdbx");
    call(&ui, "save_vault_as", json!({"id":id,"path":copy})).unwrap();
    let opened = passmanager_lib::vault::open_file(&copy, "sample password").unwrap();
    assert!(opened.db.iter_all_entries().any(|e| e.get_title() == Some("local")));
    assert_eq!(
        call(&ui, "vault_snapshot", json!({"id":id})).unwrap()["vault"]["dirty"],
        true
    );
}

#[test]
fn legacy_draft_survives_repeated_locks_without_upgrading_the_source() {
    let ui = setup();
    let fixture = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/keepassxc31.kdbx");
    let info = call(&ui, "add_vault", json!({"path":fixture})).unwrap();
    let id = &info["id"];
    let open = || call(&ui, "unlock_vault", json!({"id":id,"password":"test"})).unwrap();
    let original = open();
    call(&ui, "idle_lock", json!({"editorId":id,"editor":"draft"})).unwrap();
    call(&ui, "lock_all_vaults", json!({})).unwrap();
    call(&ui, "lock_vault", json!({"id":id})).unwrap();
    let restored = open();
    assert_eq!(restored["vault"]["format"], "KDBX3.1");
    assert_eq!(restored["vault"]["canSave"], false);
    assert_eq!(restored["entries"], original["entries"]);
    assert_eq!(restored["editorDraft"], "draft");
}

#[test]
fn manual_lock_requires_explicit_discard_and_lock_all_rejects_atomically() {
    let ui = setup();
    let dir = tempfile::tempdir().unwrap();
    let create = |name: &str| {
        call(
            &ui,
            "create_vault",
            json!({"path":dir.path().join(name),"password":"sample password","name":name}),
        )
        .unwrap()
    };
    // Чистая база идёт первой, чтобы заметить частичную блокировку при отказе.
    let clean = create("clean.kdbx");
    let dirty = create("dirty.kdbx");
    let id = &dirty["vault"]["id"];
    let clean_id = &clean["vault"]["id"];
    call(
        &ui,
        "create_entry",
        json!({"vaultId":id,"groupId":dirty["root"]["id"],"input":{"title":"unsaved local edit"}}),
    )
    .unwrap();
    let list_before = call(&ui, "list_vaults", json!({})).unwrap();
    let snapshot_before = call(&ui, "vault_snapshot", json!({"id":id})).unwrap();

    for args in [json!({"id":id}), json!({"id":id,"discardChanges":false})] {
        assert_eq!(call(&ui, "lock_vault", args).unwrap_err()["code"], "dirty");
        assert_eq!(call(&ui, "vault_snapshot", json!({"id":id})).unwrap(), snapshot_before);
    }
    for args in [json!({}), json!({"discardChanges":false})] {
        assert_eq!(call(&ui, "lock_all_vaults", args).unwrap_err()["code"], "dirty");
        assert_eq!(call(&ui, "list_vaults", json!({})).unwrap(), list_before);
        assert_eq!(call(&ui, "vault_snapshot", json!({"id":id})).unwrap(), snapshot_before);
    }

    assert_eq!(call(&ui, "lock_vault", json!({"id":clean_id})).unwrap()["locked"], true);
    assert_eq!(
        call(&ui, "lock_vault", json!({"id":id,"discardChanges":true})).unwrap()["locked"],
        true
    );
    let reopened = call(&ui, "unlock_vault", json!({"id":id,"password":"sample password"})).unwrap();
    assert_eq!(reopened["entries"], json!([]));
    call(
        &ui,
        "create_entry",
        json!({"vaultId":id,"groupId":reopened["root"]["id"],"input":{"title":"second unsaved edit"}}),
    )
    .unwrap();
    let locked = call(&ui, "lock_all_vaults", json!({"discardChanges":true})).unwrap();
    assert!(
        locked
            .as_array()
            .unwrap()
            .iter()
            .all(|vault| vault["locked"] == true && vault["dirty"] == false)
    );
}

#[test]
fn server_accounts_survive_save_and_only_non_secrets_are_searchable() {
    let ui = setup();
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("devices.kdbx");
    let snapshot = call(
        &ui,
        "create_vault",
        json!({"path":path,"password":"test password","name":"devices"}),
    )
    .unwrap();
    let id = &snapshot["vault"]["id"];
    let key = "test-key-line-one\ntest-key-line-two\n";
    let otp_one = "JBSWY3DPEHPK3PXP";
    let otp_two = "otpauth://totp/backup?secret=MFRGGZDFMZTWQ2LK&digits=8&period=45";
    // Даже при отсутствии флага в запросе секреты должен защитить сам бэкенд.
    let input = json!({
        "kind":"server","title":"Edge","url":"192.0.2.7","username":"primary","password":"one-secret",
        "tags":["network"],"totp":"ONSWG4TFOQ",
        "customFields":[
            {"key":"Passmanager.DeviceType","value":"Маршрутизатор"},
            {"key":"Passmanager.Access.1.Protocol","value":"HTTPS"},
            {"key":"Passmanager.Access.1.Port","value":"443"},
            {"key":"Passmanager.Access.1.Totp","value":otp_one},
            {"key":"Passmanager.Access.2.Username","value":"backup-user"},
            {"key":"Passmanager.Access.2.Password","value":"second-secret"},
            {"key":"Passmanager.Access.2.Protocol","value":"SSH"},
            {"key":"Passmanager.Access.2.Port","value":"2222"},
            {"key":"Passmanager.Access.2.PrivateKey","value":key},
            {"key":"Passmanager.Access.2.Passphrase","value":"phrase-secret"},
            {"key":"Passmanager.Address.1","value":"vlan.example"},
            {"key":"Passmanager.Access.2.Address","value":"vlan.example"},
            {"key":"Passmanager.Access.2.Role","value":"maintenance"},
            {"key":"Passmanager.Access.2.Environment","value":"staging"},
            {"key":"Passmanager.Access.2.RotateAt","value":"2027-01-19"},
            {"key":"Passmanager.Access.2.Totp","value":otp_two},
            {"key":"Passmanager.Access.4.Username","value":"third-user"},
            {"key":"Passmanager.Access.4.TOTP","value":otp_one}
        ]
    });
    let record = call(
        &ui,
        "create_entry",
        json!({"vaultId":id,"groupId":snapshot["root"]["id"],"input":input.clone()}),
    )
    .unwrap();
    call(&ui, "save_vault", json!({"id":id,"allowUpgrade":false})).unwrap();
    call(&ui, "lock_vault", json!({"id":id})).unwrap();
    let after = call(&ui, "unlock_vault", json!({"id":id,"password":"test password"})).unwrap();
    assert_eq!(after["entries"][0]["kind"], "server");
    assert_eq!(after["entries"][0]["accessCount"], 3);
    assert_eq!(after["entries"][0]["hasTotp"], true);
    let detail = call(&ui, "entry_detail", json!({"vaultId":id,"entryId":record["id"]})).unwrap();
    assert_eq!(detail["customFields"], record["customFields"]);
    assert_eq!(detail["password"], "one-secret");
    let opened = passmanager_lib::vault::open_file(&path, "test password").unwrap();
    let entry = opened.db.iter_all_entries().next().unwrap();
    for (name, value) in [
        ("Password", "second-secret"),
        ("PrivateKey", key),
        ("Passphrase", "phrase-secret"),
    ] {
        let field = &entry.fields[&format!("Passmanager.Access.2.{name}")];
        assert!(field.is_protected());
        assert_eq!(field.get(), value);
    }
    for (number, name, value) in [("1", "Totp", otp_one), ("2", "Totp", otp_two), ("4", "TOTP", otp_one)] {
        let field = &entry.fields[&format!("Passmanager.Access.{number}.{name}")];
        assert!(field.is_protected());
        assert_eq!(field.get(), value);
    }
    for query in [
        "192.0.2.7",
        "backup-user",
        "primary",
        "2222",
        "Маршрутизатор",
        "vlan.example",
        "maintenance",
        "staging",
    ] {
        let hits = call(&ui, "search_entries", json!({"query":query})).unwrap();
        assert_eq!(hits.as_array().unwrap().len(), 1);
        assert!(!hits.to_string().contains("secret"));
    }
    for query in [
        "one-secret",
        "test-key-line",
        "phrase-secret",
        "second-secret",
        otp_one,
        "MFRGGZDFMZTWQ2LK",
        "2027-01-19",
    ] {
        assert!(!after.to_string().contains(query));
        assert_eq!(call(&ui, "search_entries", json!({"query":query})).unwrap(), json!([]));
    }
    let hits = call(&ui, "search_entries", json!({"query":"backup"})).unwrap();
    assert_eq!(
        hits[0]["access"],
        json!({
            "id":"2","username":"backup-user","protocol":"SSH","port":"2222",
            "address":"vlan.example","role":"maintenance","environment":"staging",
            "hasTotp":true,"hasPassword":true
        })
    );
    let hits = call(&ui, "search_entries", json!({"query":"Edge"})).unwrap();
    assert!(hits[0]["access"].is_null());
    let filters = json!({"vaultId":id,"kind":"server","tag":"network","protocol":"SSH","expiry":"none"});
    let hits = call(&ui, "search_entries", json!({"query":"","filters":filters})).unwrap();
    assert_eq!(hits.as_array().unwrap().len(), 2);
    assert_eq!(hits[0]["access"]["id"], "2");
    assert_eq!(hits[1]["access"]["id"], "4");
    assert_eq!(hits[1]["access"]["port"], "22");
    assert_eq!(
        call(&ui, "search_entries", json!({"query":"primary","filters":filters})).unwrap(),
        json!([])
    );

    let otp = |access_id: &str| {
        call(
            &ui,
            "totp_code",
            json!({
                "vaultId":id,"entryId":record["id"],"accessId":access_id
            }),
        )
        .unwrap()
    };
    assert_eq!(otp("1")["period"], 30);
    assert_eq!(otp("1")["code"].as_str().unwrap().len(), 6);
    assert_eq!(otp("2")["period"], 45);
    assert_eq!(otp("2")["code"].as_str().unwrap().len(), 8);
    assert_eq!(otp("4")["period"], 30);
    let standard = call(&ui, "totp_code", json!({"vaultId":id,"entryId":record["id"]})).unwrap();
    assert_eq!(standard["period"], 30);

    for key in ["otp", "Password", "TOTP", "OTP", " Passmanager.Access.2.Totp "] {
        let mut duplicate = input.clone();
        duplicate["customFields"].as_array_mut().unwrap().push(json!({
            "key":key, "value":otp_one, "protected":true
        }));
        let error = call(
            &ui,
            "update_entry",
            json!({"vaultId":id,"entryId":record["id"],"input":duplicate}),
        )
        .unwrap_err();
        assert_eq!(error["code"], "invalid_input");
        assert!(!error.to_string().contains(otp_one));
    }
    let mut invalid = input;
    invalid["customFields"].as_array_mut().unwrap().push(json!({
        "key":"Passmanager.Access.5.Totp",
        "value":"otpauth://totp/backup?secret=MFRGGZDFMZTWQ2LK&algorithm=private-error-secret"
    }));
    let error = call(
        &ui,
        "update_entry",
        json!({"vaultId":id,"entryId":record["id"],"input":invalid}),
    )
    .unwrap_err();
    assert_eq!(error["code"], "invalid_input");
    assert!(!error.to_string().contains("private-error-secret"));
    assert_eq!(call(&ui, "vault_snapshot", json!({"id":id})).unwrap(), after);
    assert_eq!(
        call(&ui, "entry_detail", json!({"vaultId":id,"entryId":record["id"]})).unwrap(),
        detail
    );
}

#[test]
fn metadata_report_and_copy_validate_over_ipc() {
    let ui = setup();
    let dir = tempfile::tempdir().unwrap();
    let snapshot = call(
        &ui,
        "create_vault",
        json!({"path":dir.path().join("entry.kdbx"),"password":"sample password","name":"metadata"}),
    )
    .unwrap();
    let vault = &snapshot["vault"]["id"];
    let root = &snapshot["root"]["id"];
    let mut input = json!({
        "kind":"server","title":"Target","username":"primary","password":"short","expiresAt":0,
        "customFields":[
            {"key":"Passmanager.Access.3.Username","value":"secondary-user"},
            {"key":"Passmanager.Access.3.Password","value":"short"}
        ]
    });
    let created = call(
        &ui,
        "create_entry",
        json!({"vaultId":vault,"groupId":root,"input":input}),
    )
    .unwrap();
    let entry = &created["id"];
    assert_eq!(created["expiresAt"], 0);
    assert_eq!(created["expired"], true);
    assert_eq!(created["favorite"], false);
    assert_eq!(
        call(
            &ui,
            "set_favorite",
            json!({"vaultId":vault,"entryId":entry,"favorite":true})
        )
        .unwrap(),
        Value::Null
    );
    let detail = call(&ui, "entry_detail", json!({"vaultId":vault,"entryId":entry})).unwrap();
    assert_eq!(detail["favorite"], true);
    assert_eq!(detail["password"], "short");
    let hits = call(&ui, "search_entries", json!({"query":"secondary-user"})).unwrap();
    let access = &hits[0]["access"];
    assert_eq!(hits[0]["entry"]["favorite"], true);
    assert_eq!(hits[0]["entry"]["hasPassword"], true);
    assert_eq!(access["hasPassword"], true);
    assert_eq!(access["hasTotp"], false);
    let report = call(&ui, "password_report", json!({})).unwrap();
    assert_eq!(report.as_array().unwrap().len(), 2);
    for id in ["1", "3"] {
        assert!(report.as_array().unwrap().contains(&json!({
            "vaultId":vault,"entryId":entry,"accessId":id,"weak":true,"reused":true,"expired":true,
            "stale":false,"rotationOverdue":false,"rotationUpcoming":false,"sshKeyReused":false,"missingTotp":false
        })));
    }

    // У тестового приложения нет плагина системного буфера обмена.
    // Проверяем IPC и отказы до вызова плагина, успешное извлечение поля — в Registry-тесте.
    let mut args = json!({
        "vaultId":vault,"entryId":entry,"accessId":"3","expected":access,
        "field":"totp","clearAfterSecs":60
    });
    assert_eq!(
        call(&ui, "copy_entry_field", args.clone()).unwrap_err()["code"],
        "no_totp"
    );
    args["field"] = json!("password");
    args["expected"] = Value::Null;
    assert_eq!(
        call(&ui, "copy_entry_field", args.clone()).unwrap_err()["code"],
        "access_changed"
    );
    args["expected"] = access.clone();
    input["customFields"][0]["value"] = json!("new user");
    input.as_object_mut().unwrap().remove("expiresAt");
    let updated = call(
        &ui,
        "update_entry",
        json!({"vaultId":vault,"entryId":entry,"input":input}),
    )
    .unwrap();
    assert_eq!(updated["expiresAt"], 0);
    assert_eq!(updated["favorite"], true);
    let error = call(&ui, "copy_entry_field", args.clone()).unwrap_err();
    assert_eq!(error["code"], "access_changed");
    assert!(!error.to_string().contains("short"));
    input["expiresAt"] = Value::Null;
    let updated = call(
        &ui,
        "update_entry",
        json!({"vaultId":vault,"entryId":entry,"input":input}),
    )
    .unwrap();
    assert_eq!(updated["expiresAt"], Value::Null);
    assert_eq!(updated["expired"], false);
    call(&ui, "delete_entry", json!({"vaultId":vault,"entryId":entry})).unwrap();
    assert!(call(&ui, "copy_entry_field", args.clone()).is_err());
    assert!(
        call(
            &ui,
            "set_favorite",
            json!({"vaultId":vault,"entryId":entry,"favorite":false})
        )
        .is_err()
    );
    assert_eq!(call(&ui, "password_report", json!({})).unwrap(), json!([]));
    call(&ui, "lock_vault", json!({"id":vault,"discardChanges":true})).unwrap();
    assert_eq!(call(&ui, "copy_entry_field", args).unwrap_err()["code"], "locked");
}

#[test]
fn password_report_flags_specific_host_accounts_and_never_returns_credentials() {
    let ui = setup();
    let dir = tempfile::tempdir().unwrap();
    let create_vault = |name| {
        call(
            &ui,
            "create_vault",
            json!({
                "path": dir.path().join(name), "password": "master password", "name": name
            }),
        )
        .unwrap()
    };
    let primary = create_vault("local.kdbx");
    let secondary = create_vault("work.kdbx");
    let shared_password = "p@ssphrase_SHARED_1234";
    let private_key = "-----BEGIN OPENSSH PRIVATE KEY-----\nPRIVATE_FIXTURE_PLACEHOLDER\n-----END OPENSSH PRIVATE KEY-----";
    let totp = "JBSWY3DPEHPK3PXP";
    let due = chrono::Local::now().date_naive().to_string();
    let upcoming = (chrono::Local::now().date_naive() + chrono::Days::new(30)).to_string();
    let first = call(&ui, "create_entry", json!({
        "vaultId": primary["vault"]["id"], "groupId": primary["root"]["id"], "input": {
            "kind": "server", "title": "Host", "username": "root", "password": "password2026!", "tags": ["2FA-Required"],
            "customFields": [
                {"key": "Passmanager.Access.1.RotateAt", "value": due},
                {"key": "Passmanager.Access.1.PrivateKey", "value": private_key},
                {"key": "Passmanager.Access.3.Username", "value": "maintainer"},
                {"key": "Passmanager.Access.3.Password", "value": shared_password},
                {"key": "Passmanager.Access.3.RotateAt", "value": upcoming},
                {"key": "Passmanager.Access.3.Totp", "value": totp},
                {"key": "Passmanager.Access.3.PrivateKey", "value": private_key.replace('\n', "\r\n")}
            ]
        }
    })).unwrap();
    let login = call(
        &ui,
        "create_entry",
        json!({
            "vaultId": secondary["vault"]["id"], "groupId": secondary["root"]["id"],
            "input": { "kind": "login", "title": "Cross-vault match", "password": shared_password }
        }),
    )
    .unwrap();

    let report = call(&ui, "password_report", json!({})).unwrap();
    let rows = report.as_array().unwrap();
    assert_eq!(rows.len(), 3);
    let host_root = rows
        .iter()
        .find(|row| row["entryId"] == first["id"] && row["accessId"] == "1")
        .unwrap();
    assert_eq!(host_root["weak"], true);
    assert_eq!(host_root["rotationOverdue"], true);
    assert_eq!(host_root["missingTotp"], true);
    assert_eq!(host_root["sshKeyReused"], true);
    let maintainer = rows
        .iter()
        .find(|row| row["entryId"] == first["id"] && row["accessId"] == "3")
        .unwrap();
    assert_eq!(maintainer["rotationUpcoming"], true);
    assert_eq!(maintainer["missingTotp"], false);
    assert_eq!(maintainer["sshKeyReused"], true);
    assert_eq!(maintainer["reused"], true);
    let login = rows
        .iter()
        .find(|row| row["entryId"] == login["id"])
        .unwrap();
    assert_eq!(login["reused"], true);
    assert_eq!(login["accessId"], Value::Null);
    for row in rows {
        assert!(row["vaultId"].is_string());
        assert!(row["entryId"].is_string());
        assert!(row.as_object().unwrap().iter().all(|(key, value)| {
            matches!(key.as_str(), "vaultId" | "entryId" | "accessId") || value.is_boolean()
        }));
    }
    let payload = report.to_string();
    for secret in [
        shared_password,
        totp,
        "PRIVATE_FIXTURE_PLACEHOLDER",
        "password2026!",
    ] {
        assert!(!payload.contains(secret));
    }
}

#[test]
fn no_touch_id_provider_preserves_password_unlock_and_never_enrolls() {
    let ui = setup();
    let fixture = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/keepassxc31.kdbx");
    let id = call(&ui, "add_vault", json!({"path":fixture})).unwrap()["id"].clone();
    let status = call(&ui, "touch_id_status", json!({"id":id})).unwrap();
    assert_eq!(
        status,
        json!({"supported":false,"available":false,"enabled":false,"reason":null,"epoch":""})
    );
    for command in ["unlock_vault_touch_id", "enable_touch_id"] {
        let error = call(&ui, command, json!({"id":id,"password":"do-not-return","epoch":""})).unwrap_err();
        assert_eq!(error["code"], "touch_id_unavailable");
        assert!(!error.to_string().contains("do-not-return"));
    }
    call(&ui, "cancel_touch_id", json!({})).unwrap();
    assert_eq!(call(&ui, "list_vaults", json!({})).unwrap()[0]["locked"], true);
    let unlocked = call(&ui, "unlock_vault", json!({"id":id,"password":"test"})).unwrap();
    assert_eq!(unlocked["vault"]["locked"], false);
}

#[test]
fn wallet_reference_matches_public_vectors_and_returns_no_secrets() {
    // Публичный вектор BIP-84/BIP-86. EVM и TRON сверены с ethers,
    // Solana с независимой реализацией SLIP-0010 micro-key-producer.
    let ui = setup();
    let phrase = format!("{}about", "abandon ".repeat(11));
    let vectors = [
        (
            "segwit",
            "m/84'/0'/0'/0/0",
            "bc1qcr8te4kr609gcawutmrza0j4xv80jy8z306fyu",
        ),
        (
            "taproot",
            "m/86'/0'/0'/0/0",
            "bc1p5cyxnuxmeuwuvkwfem96lqzszd02n6xdcjrs20cac6yqjjwudpxqkedrcr",
        ),
        ("nested", "m/49'/0'/0'/0/0", "37VucYSaXLCAsxYyAPfbSi9eh4iEcbShgf"),
        ("legacy", "m/44'/0'/0'/0/0", "1LqBGSKuX5yYUonjxT5qGfpUsXKYYWeabA"),
        ("evm", "m/44'/60'/0'/0/0", "0x9858EfFD232B4033E47d90003D41EC34EcaEda94"),
        (
            "ledger",
            "m/44'/60'/0'/0/0",
            "0x9858EfFD232B4033E47d90003D41EC34EcaEda94",
        ),
        (
            "solana",
            "m/44'/501'/0'/0'",
            "HAgk14JpMQLgt6rVgv7cBQFJWFto5Dqxi472uT3DKpqk",
        ),
        (
            "solanaShort",
            "m/44'/501'/0'",
            "GjJyeC1r2RgkuoCWMyPYkCWSGSGLcz266EaAkLA27AhL",
        ),
        ("tron", "m/44'/195'/0'/0/0", "TUEZSdKsoDHQMeZwihtdoBiN46zxhGWYdH"),
    ];
    let first = call(&ui, "wallet_addresses", json!({"phrase":phrase,"index":0})).unwrap();
    let rows = first.as_array().unwrap();
    assert_eq!(rows.len(), vectors.len());
    for (variant, path, address) in vectors {
        assert!(
            rows.contains(&json!({"variant":variant,"path":path,"address":address})),
            "{variant}"
        );
    }
    let second = call(&ui, "wallet_addresses", json!({"phrase":phrase,"index":1})).unwrap();
    for (variant, path, address) in [
        ("evm", "m/44'/60'/0'/0/1", "0x6Fac4D18c912343BF86fa7049364Dd4E424Ab9C0"),
        (
            "ledger",
            "m/44'/60'/1'/0/0",
            "0x78839F6054d7ed13918bAe0473BA31b1Ca9D7265",
        ),
        (
            "solana",
            "m/44'/501'/1'/0'",
            "Hh8QwFUA6MtVu1qAoq12ucvFHNwCcVTV7hpWjeY1Hztb",
        ),
        (
            "solanaShort",
            "m/44'/501'/1'",
            "ANf3TEKFL6jPWjzkndo4CbnNdUNkBk4KHPggJs2nu8Xi",
        ),
        (
            "segwit",
            "m/84'/0'/0'/0/1",
            "bc1qnjg0jd8228aq7egyzacy8cys3knf9xvrerkf9g",
        ),
        (
            "taproot",
            "m/86'/0'/0'/0/1",
            "bc1p4qhjn9zdvkux4e44uhx8tc55attvtyu358kutcqkudyccelu0was9fqzwh",
        ),
        ("tron", "m/44'/195'/0'/0/1", "TSeJkUh4Qv67VNFwY8LaAxERygNdy6NQZK"),
    ] {
        assert!(
            second
                .as_array()
                .unwrap()
                .contains(&json!({"variant":variant,"path":path,"address":address})),
            "{variant}"
        );
    }
}

#[test]
fn wallet_reference_rejects_bad_checksum_missing_words_and_invalid_index() {
    let ui = setup();
    for phrase in [
        "abandon ".repeat(12),
        "abandon ".repeat(11),
        "unknown-word ".repeat(12),
        "x".repeat(4097),
    ] {
        let error = call(&ui, "wallet_addresses", json!({"phrase":phrase,"index":0})).unwrap_err();
        assert_eq!(error["code"], "invalid_mnemonic");
        assert!(!error.to_string().contains(phrase.trim()));
    }
    let error = call(&ui, "wallet_addresses", json!({"phrase":"","index":2147483648u32})).unwrap_err();
    assert_eq!(error["code"], "invalid_input");
}

#[test]
fn saves_keep_configured_local_encrypted_backups() {
    use std::fs;

    let dir = tempfile::tempdir().unwrap();
    let store = dir.path().join("config/vaults.json");
    let webview = setup_with_state(AppState::new(Registry::default(), Some(store.clone())));
    assert_eq!(call(&webview, "get_backup_retention", json!({})).unwrap(), json!(10));
    call(&webview, "set_backup_retention", json!({"retention": 2})).unwrap();
    assert_eq!(
        call(&webview, "set_backup_retention", json!({"retention": 0})).unwrap_err()["code"],
        "invalid_input"
    );
    assert_eq!(call(&webview, "get_backup_retention", json!({})).unwrap(), json!(2));

    let path = dir.path().join("source.kdbx");
    let vault = call(
        &webview,
        "create_vault",
        json!({"path": path, "password": "backup-test", "name": "Backup"}),
    )
    .unwrap();
    let id = vault["vault"]["id"].as_str().unwrap();
    let root = vault["root"]["id"].as_str().unwrap();
    let backups = dir.path().join(".passmanager-backups");
    let copy = dir.path().join("copy.kdbx");
    let save_as = json!({"id": id, "path": copy});
    call(&webview, "save_vault_as", save_as.clone()).unwrap();
    let copy_bytes = fs::read(&copy).unwrap();
    assert!(call(&webview, "save_vault_as", save_as).is_err());
    assert_eq!(fs::read(&copy).unwrap(), copy_bytes);
    assert!(!backups.exists());

    let mut previous = Vec::new();
    for name in ["First edit", "Second edit", "Third edit"] {
        previous.push(fs::read(&path).unwrap());
        call(
            &webview,
            "create_group",
            json!({"vaultId": id, "parentId": root, "name": name}),
        )
        .unwrap();
        call(&webview, "save_vault", json!({"id": id, "allowUpgrade": false})).unwrap();
    }

    let paths = fs::read_dir(backups.join("source.kdbx"))
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .filter(|path| path.extension().is_some_and(|ext| ext == "kdbx"))
        .collect::<Vec<_>>();
    assert_eq!(paths.len(), 2);
    let contents = paths.iter().map(fs::read).collect::<Result<Vec<_>, _>>().unwrap();
    assert!(contents.contains(&previous[1]) && contents.contains(&previous[2]));
    for backup in paths {
        assert!(passmanager_lib::vault::open_file(&backup, "backup-test").is_ok());
    }
    let restarted = setup_with_state(AppState::new(Registry::default(), Some(store)));
    assert_eq!(call(&restarted, "get_backup_retention", json!({})).unwrap(), json!(2));
}

#[test]
fn restart_recovers_editor_and_entry_mutation_supersedes_late_checkpoints() {
    use keepass::{config::KdfConfig, db::Database};
    use passmanager_lib::vault::new_database_config;

    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("vault.kdbx");
    let recovery = temp.path().join("recovery");
    let mut config = new_database_config();
    config.kdf_config = KdfConfig::Aes { rounds: 10 };
    Database::with_config(config)
        .save(
            &mut std::fs::File::create(&path).unwrap(),
            keepass::DatabaseKey::new().with_password("test"),
        )
        .unwrap();
    let ui = setup_with_state(AppState::new(Registry::with_recovery(recovery.clone()), None));
    let added = call(&ui, "add_vault", json!({"path":path})).unwrap();
    let id = added["id"].as_str().unwrap();
    let unlocked = call(&ui, "unlock_vault", json!({"id":id,"password":"test"})).unwrap();
    let serialized = r#"{"title":"unsubmitted"}"#;
    call(
        &ui,
        "checkpoint_editor",
        json!({
            "id":id,"session":unlocked["editorSession"],"sequence":1,"editor":serialized
        }),
    )
    .unwrap();
    assert!(
        call(&ui, "vault_snapshot", json!({"id":id}))
            .unwrap()
            .get("editorDraft")
            .is_none()
    );
    drop(ui);

    let mut restarted = Registry::with_recovery(recovery.clone());
    let recovered = restarted.add(&path).unwrap();
    assert!(recovered.locked && recovered.dirty);
    let ui = setup_with_state(AppState::new(restarted, None));
    let unlocked = call(&ui, "unlock_vault", json!({"id":id,"password":"test"})).unwrap();
    assert_eq!(unlocked["editorDraft"], serialized);
    let session = &unlocked["editorSession"];
    call(
        &ui,
        "create_entry",
        json!({
            "vaultId":id,"groupId":unlocked["root"]["id"],"input":{"title":"applied","password":"secret"},
            "editorCheckpoint":{"session":session,"sequence":3}
        }),
    )
    .unwrap();
    let late = call(
        &ui,
        "checkpoint_editor",
        json!({"id":id,"session":session,"sequence":2,"editor":serialized}),
    )
    .unwrap_err();
    assert_eq!(late["code"], "stale");
    drop(ui);

    let mut restarted = Registry::with_recovery(recovery);
    assert!(restarted.add(&path).unwrap().dirty);
    let ui = setup_with_state(AppState::new(restarted, None));
    let unlocked = call(&ui, "unlock_vault", json!({"id":id,"password":"test"})).unwrap();
    assert!(unlocked.get("editorDraft").is_none());
    assert_eq!(unlocked["entries"].as_array().unwrap().len(), 1);
    assert_eq!(unlocked["entries"][0]["title"], "applied");
}
