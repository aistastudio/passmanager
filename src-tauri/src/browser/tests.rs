use super::*;
use crate::error::{AppError, AppResult};
use crate::sync::credentials::{CredentialStore, Interaction, MemoryStore};
use crate::vault::{OpenVault, Registry, VaultKey, new_database_config};
use keepass::db::{Database, fields};
use serde_json::{Value, json};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use tauri::test::{MockRuntime, mock_builder, mock_context, noop_assets};
use tokio::io::{AsyncWriteExt, DuplexStream};

const SITE: &str = "https://example.test";
const TOKEN: &str = "abcdef0123456789abcdef0123456789abcdef0123456789abcdef0123456789";

fn app() -> tauri::App<MockRuntime> {
    app_with_credentials(Arc::new(MemoryStore::default()))
}

fn app_with_credentials(credentials: Arc<dyn CredentialStore>) -> tauri::App<MockRuntime> {
    let mut registry = Registry::default();
    let mut db = Database::with_config(new_database_config());
    {
        let mut root = db.root_mut();
        let mut login = root.add_entry();
        login.set_unprotected(fields::URL, SITE);
        login.set_unprotected(fields::USERNAME, "demo");
        login.set_protected(fields::PASSWORD, "example-password");
        login.set_protected(
            fields::OTP,
            "otpauth://totp/demo?secret=JBSWY3DPEHPK3PXP&digits=6",
        );
    }
    registry
        .install_new(
            "test.kdbx".into(),
            OpenVault {
                db,
                key: VaultKey::new("example"),
                source_hash: String::new(),
            },
        )
        .unwrap();
    let app = mock_builder()
        .manage(AppState::with_credentials(
            registry,
            None,
            None,
            credentials,
        ))
        .build(mock_context(noop_assets()))
        .unwrap();
    // In-memory transport only. No real registration or user configuration.
    app.state::<AppState>().browser.access().listener = Some(mock_listener());
    app
}

fn pair() -> Value {
    json!({"version":1,"token":TOKEN,"action":"pair"})
}
fn login() -> Value {
    json!({"version":1,"token":TOKEN,"action":"login","origin":SITE})
}
fn code() -> String {
    crate::sync::sha256_hex(TOKEN.as_bytes())[..6].to_uppercase()
}

async fn send(app: &tauri::App<MockRuntime>, request: Value) -> DuplexStream {
    let (mut client, server) = tokio::io::duplex(8192);
    tokio::spawn(serve(app.handle().clone(), server, 0));
    host::send(&mut client, &serde_json::to_vec(&request).unwrap())
        .await
        .unwrap();
    client
}

async fn reply(mut client: DuplexStream) -> Value {
    let packet = timeout(Duration::from_secs(3), host::receive(&mut client, 8192))
        .await
        .unwrap()
        .unwrap();
    serde_json::from_slice(&packet).unwrap()
}

async fn prompt(app: &tauri::App<MockRuntime>) -> Prompt {
    timeout(Duration::from_secs(3), async {
        loop {
            if let Some(p) = browser_pending(app.state()) {
                return p;
            }
            tokio::task::yield_now().await;
        }
    })
    .await
    .unwrap()
}

async fn connect(app: &tauri::App<MockRuntime>) {
    let client = send(app, pair()).await;
    let p = prompt(app).await;
    assert!(p.choices.is_empty());
    assert!(!serde_json::to_string(&p).unwrap().contains(TOKEN));
    browser_respond(app.state(), p.id, None, Some(code()), false).unwrap();
    assert!(browser_respond(app.state(), p.id, None, Some(code()), false).is_err());
    assert_eq!(reply(client).await, json!({"ok":true}));
}

#[test]
fn rejects_extra_fields_bad_tokens_and_noncanonical_requests() {
    for (field, value) in [
        ("action", json!("list")),
        ("token", json!("abc")),
        ("vault", json!("test.kdbx")),
        ("vault", json!("A".repeat(64))),
        ("version", json!(2)),
        ("password", json!("never")),
        ("origin", json!("http://example.test")),
        ("origin", json!("https://example.test/login")),
    ] {
        let mut msg = login();
        msg[field] = value;
        assert!(parse(&serde_json::to_vec(&msg).unwrap()).is_none());
    }
    let mut msg = pair();
    msg["origin"] = json!(SITE);
    assert!(parse(&serde_json::to_vec(&msg).unwrap()).is_none());
}

#[tokio::test]
async fn requires_pairing_and_one_approval_for_one_fill() {
    let app = app();
    assert_eq!(reply(send(&app, login()).await).await["error"], "unpaired");
    let client = send(&app, pair()).await;
    let p = prompt(&app).await;
    assert!(browser_respond(app.state(), p.id, None, Some("WRONG!".into()), false).is_err());
    assert_eq!(reply(client).await["error"], "denied");
    assert_eq!(browser_status(app.state()).paired, 0);
    connect(&app).await;
    let client = send(&app, login()).await;
    let p = prompt(&app).await;
    assert_eq!(reply(send(&app, login()).await).await["error"], "busy");
    assert_eq!(p.origin.as_deref(), Some(SITE));
    let display = serde_json::to_string(&p).unwrap();
    assert!(!display.contains("example-password"));
    let selected = serde_json::to_value(&p).unwrap()["choices"][0]["id"]
        .as_str()
        .unwrap()
        .to_string();
    assert!(
        browser_respond(
            app.state(),
            Uuid::new_v4(),
            Some(selected.clone()),
            None,
            false
        )
        .is_err()
    );
    browser_respond(app.state(), p.id, Some(selected.clone()), None, false).unwrap();
    let mut filled = reply(client).await;
    assert_eq!(
        filled
            .as_object_mut()
            .unwrap()
            .remove("fillSession")
            .unwrap()
            .as_str()
            .unwrap()
            .len(),
        64
    );
    assert_eq!(
        filled,
        json!({"ok":true,"username":"demo","password":"example-password","vault":app.state::<AppState>().registry().browser_vaults(SITE)[0]["id"]})
    );
    let client = send(&app, login()).await;
    let p = prompt(&app).await;
    browser_respond(app.state(), p.id, Some(selected), None, false).unwrap();
    assert_eq!(reply(client).await["error"], "denied");
}

#[tokio::test]
async fn locking_cancellation_and_revocation_invalidate_pending_requests() {
    let app = app();
    connect(&app).await;
    let client = send(&app, login()).await;
    let p = prompt(&app).await;
    let selected = serde_json::to_value(&p).unwrap()["choices"][0]["id"]
        .as_str()
        .unwrap()
        .to_string();
    app.state::<AppState>()
        .registry()
        .lock("test.kdbx")
        .unwrap();
    browser_respond(app.state(), p.id, Some(selected), None, false).unwrap();
    assert_eq!(reply(client).await["error"], "denied");
    let client = send(&app, login()).await;
    assert!(prompt(&app).await.choices.is_empty());
    app.state::<AppState>().browser.cancel();
    assert_eq!(reply(client).await["error"], "denied");
    let client = send(&app, login()).await;
    let p = prompt(&app).await;
    assert_eq!(
        browser_revoke(app.handle().clone(), app.state())
            .unwrap()
            .paired,
        0
    );
    assert!(browser_respond(app.state(), p.id, None, None, false).is_err());
    assert_eq!(reply(client).await["error"], "denied");
    assert_eq!(reply(send(&app, login()).await).await["error"], "unpaired");
}

#[tokio::test]
async fn os_lock_immediately_cancels_pending_and_partial_browser_messages() {
    let app = app();
    connect(&app).await;
    let inflight = send(&app, login()).await;
    let old = prompt(&app).await;

    let (mut client, server) = tokio::io::duplex(8192);
    let pending_read = serve(app.handle().clone(), server, 0);
    let (mut waiting_client, waiting_server) = tokio::io::duplex(8192);
    tokio::spawn(serve(app.handle().clone(), waiting_server, 0));
    client.write_all(&[1, 0]).await.unwrap();

    crate::os_session::simulate_screen_lock(app.handle(), true);
    assert!(browser_pending(app.state()).is_none());
    assert!(
        browser_respond(
            app.state(),
            old.id,
            Some(old.choices[0].id.clone()),
            None,
            true
        )
        .is_err()
    );
    assert_eq!(reply(inflight).await["error"], "denied");
    let diagnostic = json!({"version":1,"token":TOKEN,"action":"check"});
    assert_eq!(
        reply(send(&app, diagnostic).await).await["error"],
        "session_changed"
    );
    assert!(
        timeout(
            Duration::from_secs(1),
            host::receive(&mut waiting_client, 8192)
        )
        .await
        .unwrap()
        .is_err()
    );

    crate::os_session::simulate_screen_lock(app.handle(), false);
    pending_read.await;
    assert!(host::receive(&mut client, 8192).await.is_err());
}

#[tokio::test]
async fn lock_cancels_a_secret_reply_while_the_client_is_reading_it() {
    let app = app();
    connect(&app).await;
    let (mut client, server) = tokio::io::duplex(4);
    tokio::spawn(serve(app.handle().clone(), server, 0));
    host::send(&mut client, &serde_json::to_vec(&login()).unwrap())
        .await
        .unwrap();
    let pending = prompt(&app).await;
    browser_respond(
        app.state(),
        pending.id,
        Some(pending.choices[0].id.clone()),
        None,
        true,
    )
    .unwrap();
    let mut prefix = [0; 4];
    timeout(Duration::from_secs(1), client.read_exact(&mut prefix))
        .await
        .unwrap()
        .unwrap();

    crate::os_session::simulate_screen_lock(app.handle(), true);
    let mut packet = vec![0; u32::from_ne_bytes(prefix) as usize];
    let result = timeout(Duration::from_secs(1), client.read_exact(&mut packet))
        .await
        .unwrap();
    assert_eq!(
        result.unwrap_err().kind(),
        std::io::ErrorKind::UnexpectedEof
    );
}

#[tokio::test]
async fn fill_session_check_rejects_old_replies_and_preserves_pairing() {
    let app = app();
    connect(&app).await;
    let fill = approve_and_remember(&app, login()).await;
    let check =
        json!({"version":1,"token":TOKEN,"action":"check","fillSession":fill["fillSession"]});
    assert_eq!(reply(send(&app, check.clone()).await).await["ok"], true);

    let state = app.state::<AppState>();
    state.browser.cancel();
    assert_eq!(reply(send(&app, check).await).await["error"], "stale");
    assert!(browser_pending(app.state()).is_none());

    let fill = approve_and_remember(&app, login()).await;
    let mut check =
        json!({"version":1,"token":TOKEN,"action":"check","fillSession":fill["fillSession"]});
    crate::os_session::simulate_screen_lock(app.handle(), true);
    assert_eq!(
        reply(send(&app, check.clone()).await).await["error"],
        "denied"
    );
    crate::os_session::simulate_screen_lock(app.handle(), false);
    timeout(Duration::from_secs(2), async {
        loop {
            let status = crate::os_session::os_session_status(app.state(), None);
            let status = serde_json::to_value(status).unwrap();
            if status["needsAck"] == true {
                crate::os_session::os_session_status(app.state(), status["epoch"].as_u64());
                break;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap();
    assert_eq!(
        reply(send(&app, check.clone()).await).await["error"],
        "stale"
    );
    check.as_object_mut().unwrap().remove("fillSession");
    assert_eq!(reply(send(&app, check).await).await["ok"], true);
}

#[tokio::test]
async fn disconnected_or_expired_prompts_cannot_be_approved() {
    let app = app();
    let client = send(&app, pair()).await;
    let p = prompt(&app).await;
    drop(client);
    timeout(Duration::from_secs(3), async {
        while browser_pending(app.state()).is_some() {
            tokio::task::yield_now().await;
        }
    })
    .await
    .unwrap();
    assert!(browser_respond(app.state(), p.id, None, Some(code()), false).is_err());
    let client = send(&app, pair()).await;
    let p = prompt(&app).await;
    app.state::<AppState>()
        .browser
        .access()
        .pending
        .as_mut()
        .unwrap()
        .wall_deadline = SystemTime::UNIX_EPOCH;
    assert!(browser_pending(app.state()).is_none());
    assert!(browser_respond(app.state(), p.id, None, Some(code()), false).is_err());
    drop(client);
}

#[tokio::test]
async fn reconnecting_a_paired_session_does_not_consume_a_slot() {
    let app = app();
    connect(&app).await;
    let state = app.state::<AppState>();
    let mut access = state.browser.access();
    for i in 0..15 {
        access
            .pairings
            .pair(&i.to_string(), None, false, state.credentials(), || true)
            .unwrap();
    }
    drop(access);
    connect(&app).await;
    assert_eq!(browser_status(app.state()).paired, 16);
    let mut new_request = pair();
    new_request["token"] = json!("f".repeat(64));
    assert_eq!(reply(send(&app, new_request).await).await["error"], "busy");
}

#[tokio::test]
async fn disabling_during_approval_revokes_sessions_and_rejects_stale_connections() {
    let app = app();
    connect(&app).await;
    let client = send(&app, login()).await;
    let pending = prompt(&app).await;
    let state = app.state::<AppState>();
    state.browser.stop().await;
    assert!(!browser_status(app.state()).enabled);
    assert_eq!(browser_status(app.state()).paired, 0);
    assert!(browser_pending(app.state()).is_none());
    assert!(browser_respond(app.state(), pending.id, None, None, false).is_err());
    assert_eq!(reply(client).await["error"], "denied");
    assert_eq!(reply(send(&app, pair()).await).await["error"], "disabled");
    // Simulate a previous listener's delayed request after a fresh enable.
    {
        let mut access = state.browser.access();
        access.epoch += 1;
        access.listener = Some(mock_listener());
    }
    assert_eq!(reply(send(&app, pair()).await).await["error"], "disabled");
    assert!(browser_pending(app.state()).is_none());
}

fn mock_listener() -> ListenerTask {
    let (stop, shutdown) = oneshot::channel();
    ListenerTask {
        stop,
        task: tauri::async_runtime::spawn(async move {
            let _ = shutdown.await;
        }),
    }
}

// Exercise the actual accept loop and shutdown with an isolated, platform-specific
// endpoint. No changes to the user's Native Messaging registration.
#[cfg(any(windows, target_os = "macos"))]
pub(super) async fn stop_during_pairing(
    listener: transport::Listener,
    mut client: impl AsyncRead + AsyncWrite + Unpin,
) {
    let app = app();
    let state = app.state::<AppState>();
    state.browser.stop().await;
    state.browser.access().listener = Some(listen(app.handle().clone(), listener, 0));
    host::send(&mut client, &serde_json::to_vec(&pair()).unwrap())
        .await
        .unwrap();
    let p = prompt(&app).await;
    timeout(Duration::from_secs(3), state.browser.stop())
        .await
        .expect("shutdown must not wait for approval");
    assert!(browser_pending(app.state()).is_none());
    assert!(browser_respond(app.state(), p.id, None, Some(code()), false).is_err());
    // Shutdown may close the stream or deliver a denial, never a successful pairing.
    if let Ok(bytes) = timeout(Duration::from_secs(3), host::receive(&mut client, 8192))
        .await
        .expect("stopped listener left a connection open")
    {
        assert_eq!(
            serde_json::from_slice::<Value>(&bytes).unwrap()["ok"],
            false
        );
    }
}

async fn approve_and_remember(app: &tauri::App<MockRuntime>, request: Value) -> Value {
    let client = send(app, request).await;
    let p = prompt(app).await;
    let choice = serde_json::to_value(&p).unwrap()["choices"][0]["id"]
        .as_str()
        .unwrap()
        .to_owned();
    browser_respond(app.state(), p.id, Some(choice), None, true).unwrap();
    reply(client).await
}

#[tokio::test]
async fn vault_picker_requires_pairing_and_exposes_only_site_scoped_metadata() {
    let app = app();
    let mut list = login();
    list["action"] = json!("vaults");
    assert_eq!(
        reply(send(&app, list.clone()).await).await["error"],
        "unpaired"
    );
    connect(&app).await;
    let first = reply(send(&app, list.clone()).await).await;
    let row = &first["vaults"][0];
    assert_eq!(row.as_object().unwrap().len(), 3);
    assert_eq!(row["locked"], false);
    assert!(row["name"].is_string());
    assert_eq!(row["id"].as_str().unwrap().len(), 64);
    assert!(!first.to_string().contains("demo"));
    assert!(!first.to_string().contains("example-password"));
    list["origin"] = json!("https://example.test:7443");
    let other = reply(send(&app, list.clone()).await).await;
    assert_ne!(other["vaults"][0]["id"], row["id"]);
    list["vault"] = row["id"].clone();
    assert!(parse(&serde_json::to_vec(&list).unwrap()).is_none());
    list["action"] = json!("login");
    assert_eq!(
        reply(send(&app, list).await).await["error"],
        "vault_missing"
    );
    assert!(browser_pending(app.state()).is_none());
}

#[tokio::test]
async fn remembered_fills_are_per_session_site_vault_and_action_and_can_be_forgotten() {
    let app = app();
    connect(&app).await;
    let first = approve_and_remember(&app, login()).await;
    let mut request = login();
    request["vault"] = first["vault"].clone();
    assert_eq!(reply(send(&app, request.clone()).await).await, first);
    let mut foreign = request.clone();
    foreign["token"] = json!("1".repeat(64));
    assert_eq!(
        reply(send(&app, foreign.clone()).await).await["error"],
        "unpaired"
    );
    // A second legitimately paired profile still needs its own approval.
    let mut other_pair = pair();
    other_pair["token"] = foreign["token"].clone();
    let client = send(&app, other_pair).await;
    let p = prompt(&app).await;
    let other_code = crate::sync::sha256_hex(foreign["token"].as_str().unwrap().as_bytes());
    browser_respond(
        app.state(),
        p.id,
        None,
        Some(other_code[..6].to_owned()),
        false,
    )
    .unwrap();
    assert_eq!(reply(client).await["ok"], true);
    let client = send(&app, foreign).await;
    let p = prompt(&app).await;
    browser_respond(app.state(), p.id, None, None, false).unwrap();
    assert_eq!(reply(client).await["error"], "denied");

    let mut otp = request.clone();
    otp["action"] = json!("totp");
    assert_eq!(approve_and_remember(&app, otp.clone()).await["ok"], true);
    let code = reply(send(&app, otp.clone()).await).await;
    assert_eq!(code["code"].as_str().unwrap().len(), 6);
    assert!(code.get("password").is_none());
    assert!(!code.to_string().contains("JBSWY3"));
    assert_eq!(reply(send(&app, request.clone()).await).await, first);

    let mut forget = login();
    forget["action"] = json!("forget");
    assert_eq!(reply(send(&app, forget).await).await, json!({"ok":true}));
    for action in [request, otp] {
        let client = send(&app, action).await;
        let p = prompt(&app).await;
        assert_eq!(p.vault_id.as_deref(), Some("test.kdbx"));
        browser_respond(app.state(), p.id, None, None, false).unwrap();
        assert_eq!(reply(client).await["error"], "denied");
    }
}

#[tokio::test]
async fn all_vaults_never_reuses_a_grant_and_lock_or_repair_clears_it() {
    let app = app();
    connect(&app).await;
    let mut request = login();
    request["vault"] = approve_and_remember(&app, login()).await["vault"].clone();
    let client = send(&app, login()).await;
    let p = prompt(&app).await;
    assert!(p.vault_id.is_none());
    browser_respond(app.state(), p.id, None, None, false).unwrap();
    assert_eq!(reply(client).await["error"], "denied");
    connect(&app).await;
    assert_eq!(
        approve_and_remember(&app, request.clone()).await["ok"],
        true
    );
    app.state::<AppState>().browser.cancel();
    assert_eq!(
        approve_and_remember(&app, request.clone()).await["ok"],
        true
    );
    app.state::<AppState>()
        .registry()
        .lock("test.kdbx")
        .unwrap();
    let client = send(&app, request).await;
    let p = prompt(&app).await;
    assert!(p.choices.is_empty());
    assert_eq!(p.vault_id.as_deref(), Some("test.kdbx"));
    browser_respond(app.state(), p.id, None, None, false).unwrap();
    assert_eq!(reply(client).await["error"], "denied");
}

#[path = "site_tests.rs"]
mod site_tests;

#[derive(Default)]
struct RecordingStore {
    values: MemoryStore,
    reads: AtomicUsize,
    prompts: AtomicUsize,
    writes: AtomicUsize,
    blocked: AtomicBool,
}

impl CredentialStore for RecordingStore {
    fn get(&self, key: &str, interaction: Interaction) -> AppResult<Option<String>> {
        if interaction == Interaction::UserInitiated {
            self.prompts.fetch_add(1, Ordering::Relaxed);
        } else {
            assert!(interaction == Interaction::SilentIfIdle);
        }
        self.reads.fetch_add(1, Ordering::Relaxed);
        if self.blocked.load(Ordering::Relaxed) {
            return Err(AppError::internal("Unavailable"));
        }
        self.values.get(key, interaction)
    }

    fn set(&self, _: &str, _: &str) -> AppResult<()> {
        panic!("Browser credential writes must suppress OS prompts");
    }

    fn set_silent(&self, key: &str, value: &str) -> AppResult<()> {
        self.writes.fetch_add(1, Ordering::Relaxed);
        if self.blocked.load(Ordering::Relaxed) {
            return Err(AppError::internal("Unavailable"));
        }
        self.values.set(key, value)
    }

    fn delete(&self, _: &str) {
        panic!("The empty snapshot invalidates previously approved pairings");
    }
}

fn configure_and_restore(app: &tauri::App<MockRuntime>, directory: &std::path::Path) {
    let state = app.state::<AppState>();
    let mut access = state.browser.access();
    access.pairings.configure(directory);
    access.pairings.restore(state.credentials());
}

async fn pair_client(
    app: &tauri::App<MockRuntime>,
    token: &str,
    product: Option<&str>,
    remember: bool,
) -> Value {
    let mut request = pair();
    request["token"] = json!(token);
    if let Some(product) = product {
        request["client"] = json!(product);
    }
    let client = send(app, request).await;
    let p = prompt(app).await;
    assert_eq!(serde_json::to_value(&p).unwrap()["client"], json!(product));
    let digest = crate::sync::sha256_hex(token.as_bytes());
    browser_respond(
        app.state(),
        p.id,
        None,
        Some(digest[..6].to_owned()),
        remember,
    )
    .unwrap();
    reply(client).await
}

#[tokio::test]
async fn only_consented_modern_pairings_survive_restart_and_grants_never_do() {
    let directory = tempfile::tempdir().unwrap();
    let storage = Arc::new(RecordingStore::default());
    let app = app_with_credentials(storage.clone());
    configure_and_restore(&app, directory.path());
    assert_eq!(storage.reads.load(Ordering::Relaxed), 0);
    assert_eq!(
        pair_client(&app, &"0".repeat(64), None, true).await,
        json!({"ok":true})
    );
    assert_eq!(
        pair_client(&app, &"1".repeat(64), Some("Edge"), false).await,
        json!({"ok":true,"persistent":false})
    );
    assert_eq!(storage.writes.load(Ordering::Relaxed), 0);
    assert_eq!(
        pair_client(&app, TOKEN, Some("Chrome"), true).await,
        json!({"ok":true,"persistent":true})
    );
    let fill = approve_and_remember(&app, login()).await;
    assert_eq!(storage.writes.load(Ordering::Relaxed), 1);
    let status = browser_status(app.state());
    assert_eq!(status.paired, 3);
    assert_eq!(status.grants.len(), 1);
    let saved = status.devices.iter().find(|row| row.persistent).unwrap();
    assert!(matches!(saved.client, Some(Client::Chrome)));
    assert!(saved.last_used > 0);
    let display = serde_json::to_string(&status).unwrap();
    assert!(!display.contains(TOKEN));
    assert!(!display.contains(&crate::sync::sha256_hex(TOKEN.as_bytes())));
    assert!(!display.contains("example-password"));
    let bytes = std::fs::read(directory.path().join(pairing::STORE_KEY)).unwrap();
    assert_eq!(bytes.len(), b"Passmanager browser v1\0".len() + 16);
    assert_eq!(storage.reads.load(Ordering::Relaxed), 0);

    let reopened = app_with_credentials(storage.clone());
    configure_and_restore(&reopened, directory.path());
    let restored = browser_status(reopened.state());
    assert_eq!(restored.paired, 1);
    assert_eq!(restored.devices[0].id, saved.id);
    assert!(restored.grants.is_empty());
    assert_eq!(storage.reads.load(Ordering::Relaxed), 1);
    let mut request = login();
    request["vault"] = fill["vault"].clone();
    let client = send(&reopened, request).await;
    let p = prompt(&reopened).await;
    browser_respond(reopened.state(), p.id, None, None, false).unwrap();
    assert_eq!(reply(client).await["error"], "denied");
    for token in ["0".repeat(64), "1".repeat(64)] {
        let mut request = login();
        request["token"] = json!(token);
        assert_eq!(
            reply(send(&reopened, request).await).await["error"],
            "unpaired"
        );
    }
}

#[tokio::test]
async fn individual_grant_and_device_revocation_are_scoped_and_cancel_pending() {
    let directory = tempfile::tempdir().unwrap();
    let storage = Arc::new(RecordingStore::default());
    let app = app_with_credentials(storage.clone());
    configure_and_restore(&app, directory.path());
    let other_token = "b".repeat(64);
    assert_eq!(
        pair_client(&app, TOKEN, Some("Chrome"), true).await["ok"],
        true
    );
    assert_eq!(
        pair_client(&app, &other_token, Some("Brave"), true).await["ok"],
        true
    );
    let fill = approve_and_remember(&app, login()).await;
    let mut otp = login();
    otp["action"] = json!("totp");
    otp["vault"] = fill["vault"].clone();
    assert_eq!(approve_and_remember(&app, otp.clone()).await["ok"], true);
    let rows = browser_status(app.state());
    assert_eq!(rows.grants.len(), 2);
    let login_grant = rows
        .grants
        .iter()
        .find(|grant| grant.action == Action::Login)
        .unwrap();
    assert_eq!(login_grant.origin, SITE);
    assert!(!login_grant.vault.is_empty());
    let client = send(&app, login()).await;
    let p = prompt(&app).await;
    let remaining =
        browser_revoke_grant(app.handle().clone(), app.state(), login_grant.id).unwrap();
    assert_eq!(remaining.grants.len(), 1);
    assert_eq!(remaining.grants[0].action, Action::Totp);
    assert!(browser_respond(app.state(), p.id, None, None, false).is_err());
    assert_eq!(reply(client).await["error"], "denied");
    assert_eq!(reply(send(&app, otp).await).await["ok"], true);

    let client = send(&app, login()).await;
    let p = prompt(&app).await;
    let remaining =
        browser_revoke_device(app.handle().clone(), app.state(), login_grant.device_id).unwrap();
    assert_eq!(remaining.paired, 1);
    assert!(remaining.grants.is_empty());
    assert!(browser_respond(app.state(), p.id, None, None, false).is_err());
    assert_eq!(reply(client).await["error"], "denied");
    let reopened = app_with_credentials(storage);
    configure_and_restore(&reopened, directory.path());
    assert_eq!(browser_status(reopened.state()).paired, 1);
    assert_eq!(
        reply(send(&reopened, login()).await).await["error"],
        "unpaired"
    );
    let mut vaults = login();
    vaults["action"] = json!("vaults");
    vaults["token"] = json!(other_token);
    assert_eq!(reply(send(&reopened, vaults).await).await["ok"], true);
}

#[tokio::test]
async fn inaccessible_persistence_never_approves_or_restores_unverified_pairings() {
    let directory = tempfile::tempdir().unwrap();
    let storage = Arc::new(RecordingStore::default());
    let app = app_with_credentials(storage.clone());
    configure_and_restore(&app, directory.path());
    assert_eq!(
        pair_client(&app, TOKEN, Some("Chrome"), true).await["ok"],
        true
    );
    storage.blocked.store(true, Ordering::Relaxed);
    let denied = app_with_credentials(storage.clone());
    configure_and_restore(&denied, directory.path());
    assert!(browser_status(denied.state()).storage_unavailable);
    assert_eq!(
        reply(send(&denied, login()).await).await["error"],
        "pairing_storage"
    );
    assert_eq!(
        pair_client(&denied, &"c".repeat(64), Some("Chromium"), true).await["error"],
        "pairing_storage"
    );
    assert_eq!(
        pair_client(&denied, TOKEN, Some("Chrome"), false).await["error"],
        "pairing_storage"
    );
    assert_eq!(browser_status(denied.state()).paired, 0);

    let row = browser_status(app.state()).devices.pop().unwrap();
    assert!(browser_revoke_device(app.handle().clone(), app.state(), row.id).is_err());
    assert_eq!(
        reply(send(&app, login()).await).await["error"],
        "pairing_storage"
    );
    storage.blocked.store(false, Ordering::Relaxed);
    let reopened = app_with_credentials(storage);
    configure_and_restore(&reopened, directory.path());
    assert_eq!(
        reply(send(&reopened, login()).await).await["error"],
        "unpaired"
    );
}

#[tokio::test]
async fn only_explicit_retry_may_prompt_for_a_saved_browser_after_upgrade() {
    let directory = tempfile::tempdir().unwrap();
    let storage = Arc::new(RecordingStore::default());
    let app = app_with_credentials(storage.clone());
    configure_and_restore(&app, directory.path());
    assert_eq!(
        pair_client(&app, TOKEN, Some("Chrome"), true).await["persistent"],
        true
    );
    let device = browser_status(app.state()).devices[0].id;

    storage.blocked.store(true, Ordering::Relaxed);
    let reopened = app_with_credentials(storage.clone());
    configure_and_restore(&reopened, directory.path());
    assert!(browser_status(reopened.state()).storage_unavailable);
    assert_eq!(
        reply(send(&reopened, login()).await).await["error"],
        "pairing_storage"
    );
    assert_eq!(storage.prompts.load(Ordering::Relaxed), 0);
    assert!(
        browser_retry_pairings(reopened.handle().clone(), reopened.state())
            .await
            .is_err()
    );
    assert_eq!(storage.prompts.load(Ordering::Relaxed), 1);
    assert_eq!(browser_status(reopened.state()).paired, 0);

    storage.blocked.store(false, Ordering::Relaxed);
    let status = browser_retry_pairings(reopened.handle().clone(), reopened.state())
        .await
        .unwrap();
    assert_eq!(status.devices[0].id, device);
    assert!(!status.storage_unavailable);
    assert!(status.grants.is_empty());
    assert!(
        browser_retry_pairings(reopened.handle().clone(), reopened.state())
            .await
            .is_err()
    );
    assert_eq!(storage.prompts.load(Ordering::Relaxed), 2);
}
