use super::*;
use crate::vault::{OpenVault, Registry, VaultKey, new_database_config};
use keepass::db::{Database, fields};
use serde_json::{Value, json};
use tauri::test::{MockRuntime, mock_builder, mock_context, noop_assets};
use tokio::io::DuplexStream;

const SITE: &str = "https://example.test";
const TOKEN: &str = "abcdef0123456789abcdef0123456789abcdef0123456789abcdef0123456789";

fn app() -> tauri::App<MockRuntime> {
    let mut registry = Registry::default();
    let mut db = Database::with_config(new_database_config());
    {
        let mut root = db.root_mut();
        let mut login = root.add_entry();
        login.set_unprotected(fields::URL, SITE);
        login.set_unprotected(fields::USERNAME, "demo");
        login.set_protected(fields::PASSWORD, "example-password");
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
        .manage(AppState::new(registry, None))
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
    browser_respond(app.state(), p.id, None, Some(code())).unwrap();
    assert!(browser_respond(app.state(), p.id, None, Some(code())).is_err());
    assert_eq!(reply(client).await, json!({"ok":true}));
}

#[test]
fn rejects_extra_fields_bad_tokens_and_noncanonical_requests() {
    for (field, value) in [
        ("action", json!("list")),
        ("token", json!("abc")),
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
    assert!(browser_respond(app.state(), p.id, None, Some("WRONG!".into())).is_err());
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
    assert!(browser_respond(app.state(), Uuid::new_v4(), Some(selected.clone()), None).is_err());
    browser_respond(app.state(), p.id, Some(selected.clone()), None).unwrap();
    assert_eq!(
        reply(client).await,
        json!({"ok":true,"username":"demo","password":"example-password"})
    );
    let client = send(&app, login()).await;
    let p = prompt(&app).await;
    browser_respond(app.state(), p.id, Some(selected), None).unwrap();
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
    browser_respond(app.state(), p.id, Some(selected), None).unwrap();
    assert_eq!(reply(client).await["error"], "denied");
    let client = send(&app, login()).await;
    assert!(prompt(&app).await.choices.is_empty());
    app.state::<AppState>().browser.cancel();
    assert_eq!(reply(client).await["error"], "denied");
    let client = send(&app, login()).await;
    let p = prompt(&app).await;
    assert_eq!(browser_revoke(app.handle().clone(), app.state()).paired, 0);
    assert!(browser_respond(app.state(), p.id, None, None).is_err());
    assert_eq!(reply(client).await["error"], "denied");
    assert_eq!(reply(send(&app, login()).await).await["error"], "unpaired");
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
    assert!(browser_respond(app.state(), p.id, None, Some(code())).is_err());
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
    assert!(browser_respond(app.state(), p.id, None, Some(code())).is_err());
    drop(client);
}

#[tokio::test]
async fn reconnecting_a_paired_session_does_not_consume_a_slot() {
    let app = app();
    connect(&app).await;
    app.state::<AppState>()
        .browser
        .access()
        .sessions
        .extend((0..15).map(|i| i.to_string()));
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
    assert!(browser_respond(app.state(), pending.id, None, None).is_err());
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
    assert!(browser_respond(app.state(), p.id, None, Some(code())).is_err());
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
