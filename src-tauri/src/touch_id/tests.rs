//! Полный путь через IPC с тестовой базой. Имитируем только границу ОС:
//! ни тестам, ни CI не нужен отпечаток или доступ к настоящим ключам.
#[path = "../../tests/support/mod.rs"]
mod support;

use super::*;
use serde_json::{Value, json};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use tauri::ipc::{CallbackFn, InvokeBody};
use tauri::test::{INVOKE_KEY, MockRuntime, mock_builder};
use tauri::webview::InvokeRequest;
use tauri::{Manager, WebviewWindow, WebviewWindowBuilder};

#[derive(Default)]
struct Fake {
    prompts: AtomicUsize,
    forgotten: AtomicUsize,
    unavailable: AtomicBool,
    invalidated: AtomicBool,
    during_prompt: Mutex<Option<Box<dyn FnOnce() + Send>>>,
}

impl Fake {
    fn prompt(&self) {
        self.prompts.fetch_add(1, Ordering::SeqCst);
        let hook = self.during_prompt.lock().unwrap().take();
        if let Some(hook) = hook {
            hook();
        }
    }
}

impl Provider for Fake {
    fn available(&self) -> AppResult<()> {
        if self.unavailable.load(Ordering::SeqCst) {
            Err(unavailable())
        } else {
            Ok(())
        }
    }

    fn seal(&self, binding: &[u8], password: &str) -> AppResult<Vec<u8>> {
        assert_eq!(password, "test");
        self.prompt();
        // Непрозрачный идентификатор заглушки, пароль никогда не пишется.
        Ok(binding.to_vec())
    }

    fn open(&self, binding: &[u8], blob: &[u8]) -> AppResult<Zeroizing<String>> {
        self.prompt();
        if binding != blob || self.invalidated.load(Ordering::SeqCst) {
            return Err(invalidated());
        }
        Ok(Zeroizing::new("test".into()))
    }

    fn forget(&self, binding: &[u8], blob: &[u8]) {
        assert_eq!(binding, blob);
        self.forgotten.fetch_add(1, Ordering::SeqCst);
    }
}

struct Harness {
    ui: WebviewWindow<MockRuntime>,
    provider: Arc<Fake>,
    dir: tempfile::TempDir,
    id: String,
}

impl Harness {
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("vault.kdbx");
        fs::copy(
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/keepassxc31.kdbx"),
            &path,
        )
        .unwrap();
        let mut registry = vault::Registry::default();
        let id = registry.add(&path).unwrap().id;
        let mut state = AppState::new(registry, Some(dir.path().join("vaults.json")));
        let provider = Arc::new(Fake::default());
        state.touch_id = Some(TouchId {
            directory: dir.path().join("bindings"),
            provider: provider.clone(),
            active: Mutex::default(),
        });
        let app = crate::with_handlers(mock_builder())
            .manage(state)
            .build(tauri::test::mock_context(tauri::test::noop_assets()))
            .unwrap();
        let ui = app.get_webview_window("main").unwrap_or_else(|| {
            WebviewWindowBuilder::new(&app, "main", Default::default())
                .build()
                .unwrap()
        });
        Self { ui, provider, dir, id }
    }

    fn call(&self, command: &str, mut body: Value) -> Result<Value, Value> {
        if matches!(command, "enable_touch_id" | "unlock_vault_touch_id") && body.get("epoch").is_none() {
            body["epoch"] = json!(self.ui.state::<AppState>().biometric().unwrap().epoch());
        }
        tauri::test::get_ipc_response(
            &self.ui,
            InvokeRequest {
                cmd: command.into(),
                callback: CallbackFn(0),
                error: CallbackFn(1),
                url: support::local_origin(),
                body: InvokeBody::Json(body),
                headers: Default::default(),
                invoke_key: INVOKE_KEY.into(),
            },
        )
        .map(|body| body.deserialize().unwrap())
    }

    fn run(&self, cmd: &str) -> Value {
        self.call(cmd, json!({"id":self.id})).unwrap()
    }

    fn password(&self, cmd: &str) {
        self.call(cmd, json!({"id":self.id,"password":"test"})).unwrap();
    }

    fn enable(&self) {
        self.password("unlock_vault");
        self.run("enable_touch_id");
    }

    fn record(&self) -> PathBuf {
        self.ui.state::<AppState>().biometric().unwrap().file(&self.id)
    }

    fn during_prompt(&self, action: impl FnOnce(State<'_, AppState>) + Send + 'static) {
        let ui = self.ui.clone();
        *self.provider.during_prompt.lock().unwrap() = Some(Box::new(move || action(ui.state::<AppState>())));
    }
}

#[test]
fn verification_from_settings_does_not_unlock_the_vault() {
    let h = Harness::new();
    assert_eq!(
        h.call("enable_touch_id", json!({"id":h.id,"password":"incorrect"}))
            .unwrap_err()["code"],
        "wrong_password"
    );
    assert_eq!(h.provider.prompts.load(Ordering::SeqCst), 0);
    assert!(!h.record().exists());
    h.password("enable_touch_id");
    assert_eq!(h.provider.prompts.load(Ordering::SeqCst), 1);
    assert_eq!(h.run("list_vaults")[0]["locked"], true);
    assert!(h.ui.state::<AppState>().registry().key_of(&h.id).is_none());
    assert_eq!(h.run("unlock_vault_touch_id")["vault"]["locked"], false);
}

#[test]
fn closed_enrollment_preserves_an_encrypted_draft_and_rejects_file_changes() {
    let h = Harness::new();
    h.password("unlock_vault");
    h.call("idle_lock", json!({"editorId":h.id,"editor":"private-draft"}))
        .unwrap();
    let before = fs::read(&h.id).unwrap();
    let (_, other) = vault::create_database("Другой файл", "test").unwrap();
    fs::write(&h.id, other).unwrap();
    assert_eq!(
        h.call("enable_touch_id", json!({"id":h.id,"password":"test"}))
            .unwrap_err()["code"],
        "external_change"
    );
    assert_eq!(h.provider.prompts.load(Ordering::SeqCst), 0);
    fs::write(&h.id, before).unwrap();
    h.password("enable_touch_id");
    assert_eq!(h.run("list_vaults")[0]["locked"], true);
    assert_eq!(h.run("unlock_vault_touch_id")["editorDraft"], "private-draft");
}

#[test]
fn open_vault_reuses_its_key_only_until_locked() {
    let h = Harness::new();
    let before = fs::read(&h.id).unwrap();
    let status = h.run("touch_id_status");
    assert_eq!(
        status,
        json!({"supported":true,"available":true,"enabled":false,"reason":null,"epoch":"0"})
    );
    let args = json!({"id":h.id});
    assert_eq!(h.call("enable_touch_id", args.clone()).unwrap_err()["code"], "locked");
    h.password("unlock_vault");
    assert_eq!(
        h.call("enable_touch_id", json!({"id":h.id,"password":"incorrect"}))
            .unwrap_err()["code"],
        "wrong_password"
    );
    assert_eq!(h.provider.prompts.load(Ordering::SeqCst), 0);
    assert!(!h.record().exists());
    assert_eq!(h.call("enable_touch_id", args).unwrap(), Value::Null);
    let bytes = fs::read(h.record()).unwrap();
    assert!(!bytes.windows(4).any(|s| s == b"test"));
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(fs::metadata(h.record()).unwrap().permissions().mode() & 0o077, 0);
    }
    assert_eq!(h.run("touch_id_status")["enabled"], true);
    h.run("lock_vault");
    assert!(h.ui.state::<AppState>().registry().key_of(&h.id).is_none());
    let other_path = h.dir.path().join("other.kdbx");
    fs::copy(&h.id, &other_path).unwrap();
    let other = h.call("add_vault", json!({"path":other_path})).unwrap()["id"]
        .as_str()
        .unwrap()
        .to_owned();
    assert_eq!(
        h.call("touch_id_status", json!({"id":other})).unwrap()["enabled"],
        false
    );
    let stolen = h.ui.state::<AppState>().biometric().unwrap().file(&other);
    fs::write(stolen, bytes).unwrap();
    assert_eq!(
        h.call("unlock_vault_touch_id", json!({"id":other})).unwrap_err()["code"],
        "touch_id_invalidated"
    );
    let snap = h.run("unlock_vault_touch_id");
    assert_eq!(snap["vault"]["locked"], false);
    assert_eq!(snap["vault"]["entryCount"], 5);
    assert_eq!(before, fs::read(&h.id).unwrap());
    h.run("lock_vault");
    h.run("remove_vault");
    assert!(!h.record().exists());
}

#[test]
fn unavailable_or_changed_biometrics_keep_draft_and_password_fallback() {
    let h = Harness::new();
    h.enable();
    h.call("idle_lock", json!({"editorId":h.id,"editor":"private-draft"}))
        .unwrap();
    h.provider.unavailable.store(true, Ordering::SeqCst);
    let status = h.run("touch_id_status");
    assert_eq!(
        (status["enabled"].as_bool(), status["available"].as_bool()),
        (Some(true), Some(false))
    );
    assert_eq!(
        h.call("unlock_vault_touch_id", json!({"id":h.id})).unwrap_err()["code"],
        "touch_id_unavailable"
    );
    h.provider.unavailable.store(false, Ordering::SeqCst);
    h.provider.invalidated.store(true, Ordering::SeqCst);
    assert_eq!(
        h.call("unlock_vault_touch_id", json!({"id":h.id})).unwrap_err()["code"],
        "touch_id_invalidated"
    );
    assert_eq!(h.run("list_vaults")[0]["locked"], true);
    let snap = h.call("unlock_vault", json!({"id":h.id,"password":"test"})).unwrap();
    assert_eq!(snap["editorDraft"], "private-draft");
    h.call("idle_lock", json!({"editorId":h.id,"editor":"updated"}))
        .unwrap();
    h.provider.unavailable.store(true, Ordering::SeqCst);
    h.run("disable_touch_id");
    assert!(!h.record().exists());
    assert_eq!(h.run("touch_id_status")["enabled"], false);
}

#[test]
fn cancellation_and_disable_win_against_late_success() {
    let h = Harness::new();
    h.password("unlock_vault");
    h.during_prompt(|state| cancel_touch_id(state));
    assert_eq!(
        h.call("enable_touch_id", json!({"id":h.id})).unwrap_err()["code"],
        "touch_id_cancelled"
    );
    assert!(!h.record().exists());
    assert_eq!(h.provider.forgotten.load(Ordering::SeqCst), 1);
    h.run("enable_touch_id");
    h.call("idle_lock", json!({"editorId":h.id,"editor":"saved draft"}))
        .unwrap();
    h.during_prompt(|state| {
        assert!(matches!(state.biometric().unwrap().begin("other", &state.biometric().unwrap().epoch(), None), Err(e) if e.code=="busy"));
        cancel_touch_id(state);
    });
    let unlock = || h.call("unlock_vault_touch_id", json!({"id":h.id}));
    assert_eq!(unlock().unwrap_err()["code"], "touch_id_cancelled");
    assert_eq!(h.run("list_vaults")[0]["locked"], true);
    assert_eq!(unlock().unwrap()["editorDraft"], "saved draft");
    h.call("idle_lock", json!({})).unwrap();
    let id = h.id.clone();
    h.during_prompt(move |state| disable_touch_id(state, id).unwrap());
    assert_eq!(unlock().unwrap_err()["code"], "touch_id_cancelled");
    assert_eq!(h.run("list_vaults")[0]["locked"], true);
    assert!(!h.record().exists());
    assert_eq!(h.provider.forgotten.load(Ordering::SeqCst), 2);
}

#[test]
fn adding_a_key_file_revokes_fast_unlock_and_prevents_reenrollment() {
    let h = Harness::new();
    let (_, writable) = vault::create_database("writable vault", "test").unwrap();
    fs::write(&h.id, writable).unwrap();
    h.enable();
    let file = h
        .dir
        .path()
        .join("vault.keyx")
        .to_string_lossy()
        .into_owned();
    h.call("create_key_file", json!({"path": file})).unwrap();
    h.call(
        "change_vault_credentials",
        json!({
            "id": h.id, "currentPassword": "test", "newPassword": "test", "newKeyFile": file
        }),
    )
    .unwrap();
    assert_eq!(h.provider.forgotten.load(Ordering::SeqCst), 1);
    assert!(!h.record().exists());
    assert_eq!(h.run("touch_id_status")["available"], false);
    assert_eq!(
        h.call("enable_touch_id", json!({"id": h.id})).unwrap_err()["code"],
        "touch_id_key_file"
    );
    h.run("lock_vault");
    assert_eq!(
        h.call("unlock_vault_touch_id", json!({"id": h.id}))
            .unwrap_err()["code"],
        "touch_id_key_file"
    );
    h.call(
        "unlock_vault",
        json!({"id": h.id, "password": "test", "keyFile": file}),
    )
    .unwrap();
    assert_eq!(h.provider.prompts.load(Ordering::SeqCst), 1);
}

#[test]
fn stale_requests_and_substituted_database_cannot_unlock() {
    let h = Harness::new();
    h.enable();
    h.run("lock_vault");
    h.during_prompt(|state| {
        state.registry().lock_all();
    });
    assert_eq!(
        h.call("unlock_vault_touch_id", json!({"id":h.id})).unwrap_err()["code"],
        "stale"
    );
    let (_, replacement) = vault::create_database("other", "test").unwrap();
    fs::write(&h.id, replacement).unwrap();
    assert_eq!(
        h.call("unlock_vault_touch_id", json!({"id":h.id})).unwrap_err()["code"],
        "touch_id_invalidated"
    );
    assert_eq!(h.run("list_vaults")[0]["locked"], true);
    h.password("unlock_vault");
    h.run("disable_touch_id");
    let path = h.id.clone();
    h.during_prompt(move |_| fs::write(&path, b"changed during prompt").unwrap());
    assert_eq!(
        h.call("enable_touch_id", json!({"id":h.id})).unwrap_err()["code"],
        "external_change"
    );
    assert!(!h.record().exists());
}

#[test]
fn cancel_precedes_delayed_unlock_or_enable_ipc() {
    let h = Harness::new();
    h.password("unlock_vault");
    let epoch = h.run("touch_id_status")["epoch"].clone();
    h.run("cancel_touch_id");
    assert_eq!(
        h.call("enable_touch_id", json!({"id":h.id,"epoch":epoch})).unwrap_err()["code"],
        "touch_id_cancelled"
    );
    assert_eq!(h.provider.prompts.load(Ordering::SeqCst), 0);
    h.run("enable_touch_id");
    h.run("lock_vault");
    let epoch = h.run("touch_id_status")["epoch"].clone();
    h.run("cancel_touch_id");
    assert_eq!(
        h.call("unlock_vault_touch_id", json!({"id":h.id,"epoch":epoch}))
            .unwrap_err()["code"],
        "touch_id_cancelled"
    );
    assert_eq!(h.provider.prompts.load(Ordering::SeqCst), 1);
    assert_eq!(h.run("list_vaults")[0]["locked"], true);
}

#[test]
fn cancel_during_registry_contention_prevents_the_prompt() {
    use std::time::{Duration, Instant};
    let h = Harness::new();
    h.enable();
    h.run("lock_vault");
    let state = h.ui.state::<AppState>();
    let device = state.biometric().unwrap();
    let held = state.registry();
    std::thread::scope(|scope| {
        let request = scope.spawn(|| h.call("unlock_vault_touch_id", json!({"id":h.id})));
        let deadline = Instant::now() + Duration::from_secs(5);
        while device.active.lock().unwrap().current.is_none() && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(5));
        }
        let registered = device.active.lock().unwrap().current.is_some();
        cancel_touch_id(state.clone());
        drop(held);
        assert!(registered);
        assert_eq!(request.join().unwrap().unwrap_err()["code"], "touch_id_cancelled");
    });
    assert_eq!(h.provider.prompts.load(Ordering::SeqCst), 1);
    assert_eq!(h.run("list_vaults")[0]["locked"], true);
}

#[cfg(unix)]
#[test]
fn redirected_storage_does_not_read_or_remove_other_files() {
    use std::os::unix::fs::symlink;
    let h = Harness::new();
    h.enable();
    h.run("lock_vault");
    let file = h.record();
    let dir = file.parent().unwrap();
    let original = h.dir.path().join("original");
    fs::rename(dir, &original).unwrap();
    symlink(&original, dir).unwrap();
    let args = json!({"id":h.id});
    assert!(h.call("unlock_vault_touch_id", args.clone()).is_err());
    assert!(h.call("remove_vault", args.clone()).is_err());
    assert!(original.join(file.file_name().unwrap()).is_file());
    fs::remove_file(dir).unwrap();
    fs::create_dir(dir).unwrap();
    symlink("missing", &file).unwrap();
    assert_eq!(h.run("touch_id_status")["enabled"], true);
    assert!(h.call("unlock_vault_touch_id", args).is_err());
    h.run("disable_touch_id");
    assert!(fs::symlink_metadata(file).is_err());
    assert_eq!(h.provider.prompts.load(Ordering::SeqCst), 1);
}
