use super::*;

#[tokio::test]
async fn metadata_permission_is_independent_and_limits_the_next_picker() {
    let app = app();
    connect(&app).await;
    let mut list = login();
    list["action"] = json!("vaults");
    assert_eq!(
        reply(send(&app, list.clone()).await).await["entries"],
        json!([])
    );
    let mut entries = login();
    entries["action"] = json!("entries");
    let client = send(&app, entries).await;
    let p = prompt(&app).await;
    let ids = serde_json::to_string(&vec![&p.choices[0].id]).unwrap();
    browser_respond(app.state(), p.id, Some(ids), None, false).unwrap();
    assert_eq!(reply(client).await, json!({"ok":true}));
    let shown = reply(send(&app, list.clone()).await).await;
    let row = &shown["entries"][0];
    assert_eq!(row["username"], "demo");
    assert_eq!(row.as_object().unwrap().len(), 4);
    assert!(!shown.to_string().contains("example-password"));
    let mut request = login();
    request["entry"] = row["id"].clone();
    request["vault"] = row["vault"].clone();
    let client = send(&app, request.clone()).await;
    let p = prompt(&app).await;
    assert_eq!(p.choices.len(), 1);
    browser_respond(app.state(), p.id, None, None, false).unwrap();
    assert_eq!(reply(client).await["error"], "denied");
    app.state::<AppState>().browser.cancel();
    assert_eq!(reply(send(&app, list).await).await["entries"], json!([]));
    assert_eq!(reply(send(&app, request).await).await["error"], "stale");
}

#[tokio::test]
async fn step_responses_only_include_the_requested_field() {
    let app = app();
    connect(&app).await;
    let mut request = login();
    request["part"] = json!("username");
    let first = approve_and_remember(&app, request.clone()).await;
    assert_eq!(first["username"], "demo");
    assert!(first.get("password").is_none());
    request["part"] = json!("password");
    request["vault"] = first["vault"].clone();
    // A grant for username alone never permits releasing a password.
    let second = approve_and_remember(&app, request.clone()).await;
    assert_eq!(reply(send(&app, request.clone()).await).await, second);
    request.as_object_mut().unwrap().remove("part");
    let both = send(&app, request).await;
    let p = prompt(&app).await;
    browser_respond(app.state(), p.id, None, None, false).unwrap();
    assert_eq!(reply(both).await["error"], "denied");
    assert_eq!(second["password"], "example-password");
    assert!(second.get("username").is_none());
}

#[tokio::test]
async fn create_requires_vault_and_exact_site_and_never_implicitly_returns_secrets() {
    let app = app();
    connect(&app).await;
    let mut create = login();
    create["action"] = json!("create");
    assert!(parse(&serde_json::to_vec(&create).unwrap()).is_none());
    let state = app.state::<AppState>();
    let (vault, id) = {
        let registry = state.registry();
        let choice = registry
            .browser_choices(Uuid::new_v4(), SITE, Action::Login, None)
            .remove(0);
        (choice.key, choice.entry.uuid().to_string())
    };
    create["vault"] = json!(vault);
    let client = send(&app, create.clone()).await;
    let p = prompt(&app).await;
    assert_eq!(p.vault_id.as_deref(), Some("test.kdbx"));
    browser_respond(app.state(), p.id, Some(id), None, false).unwrap();
    assert_eq!(reply(client).await["error"], "denied");
    for fill in [false, true] {
        create["fillAfterCreate"] = json!(fill);
        let client = send(&app, create.clone()).await;
        let p = prompt(&app).await;
        let input=serde_json::from_value(json!({"title":"Fresh","kind":"login","username":"new","password":if fill {"fixture-secret"}else{""},"url":SITE})).unwrap();
        let group = state.registry().snapshot("test.kdbx").unwrap().root.id;
        let new =
            crate::commands::create_entry(app.state(), "test.kdbx".into(), group, input, None)
                .unwrap();
        browser_respond(app.state(), p.id, Some(new.id), None, false).unwrap();
        let response = reply(client).await;
        if fill {
            assert_eq!(response["password"], "fixture-secret");
        } else {
            assert_eq!(response, json!({"ok":true,"created":true}));
        }
    }
}

// Real Chromium popup and service worker, real Rust request handler and in-memory
// KDBX. The temporary transport and automated UI approvals exist only in tests.
#[cfg(target_os = "macos")]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires Playwright and Chrome for Testing"]
async fn chromium_desktop_roundtrip() {
    let home = tempfile::Builder::new()
        .prefix("pm-e2e")
        .tempdir_in("/tmp")
        .unwrap();
    let socket = home.path().join("test.sock");
    let listener = tokio::net::UnixListener::bind(&socket).unwrap();
    let app = app();
    let handle = app.handle().clone();
    let server = tokio::spawn(async move {
        while let Ok((stream, _)) = listener.accept().await {
            tokio::spawn(serve(handle.clone(), stream, 0));
        }
    });
    let child = tokio::task::spawn_blocking(move || {
        std::process::Command::new("node")
            .arg(concat!(
                env!("CARGO_MANIFEST_DIR"),
                "/../scripts/check-chromium.cjs"
            ))
            .env("PM_TEST_SOCKET", socket)
            .status()
            .unwrap()
    });
    let mut actions = vec![];
    while !child.is_finished() {
        tokio::time::sleep(Duration::from_millis(40)).await;
        let Some(p) = browser_pending(app.state()) else {
            continue;
        };
        actions.push(p.action);
        if p.action == Action::Pair {
            tokio::time::sleep(Duration::from_millis(900)).await;
            let state = app.state::<AppState>();
            let code = state
                .browser
                .access()
                .pending
                .as_ref()
                .unwrap()
                .request
                .session[..6]
                .to_string();
            browser_respond(app.state(), p.id, None, Some(code), false).unwrap();
        } else if p.action == Action::Entries {
            let ids = serde_json::to_string(&vec![&p.choices[0].id]).unwrap();
            browser_respond(app.state(), p.id, Some(ids), None, false).unwrap();
        } else {
            assert!(matches!(p.action, Action::Login | Action::Totp));
            browser_respond(app.state(), p.id, Some(p.choices[0].id.clone()), None, true).unwrap();
        }
    }
    server.abort();
    assert!(child.await.unwrap().success());
    assert_eq!(
        actions,
        vec![Action::Pair, Action::Entries, Action::Login, Action::Totp]
    );
}

#[tokio::test]
async fn explicit_picker_never_silently_uses_a_remembered_account() {
    let app = app();
    connect(&app).await;
    for action in ["login", "totp"] {
        let mut req = login();
        req["action"] = json!(action);
        req["vault"] = approve_and_remember(&app, req.clone()).await["vault"].clone();
        req["picker"] = json!(true);
        let client = send(&app, req).await;
        let p = prompt(&app).await;
        assert_eq!(p.choices.len(), 1);
        browser_respond(app.state(), p.id, None, None, false).unwrap();
        assert_eq!(reply(client).await["error"], "denied");
    }
}

#[test]
fn approval_from_a_different_os_session_cannot_pair() {
    let app = app();
    let state = app.state::<AppState>();
    let mut access = state.browser.access();
    let (id, mut rx) = access
        .begin(parse(&serde_json::to_vec(&pair()).unwrap()).unwrap())
        .unwrap();
    access.respond(id, None, Some(code()), false).unwrap();
    let stale = state.os_session.active_epoch().unwrap().wrapping_sub(1);
    let response = access.finish(id, rx.try_recv().unwrap(), &state, stale);
    assert_eq!(
        serde_json::from_slice::<Value>(&response).unwrap()["error"],
        "denied"
    );
    assert!(access.pairings.devices.is_empty());
    assert!(access.pending.is_none());
}

#[tokio::test]
async fn whole_form_permission_cannot_fill_a_separate_password_step() {
    let app = app();
    connect(&app).await;
    let first = approve_and_remember(&app, login()).await;
    let mut step = login();
    step["vault"] = first["vault"].clone();
    for part in ["username", "password"] {
        step["part"] = json!(part);
        let request = send(&app, step.clone()).await;
        let p = prompt(&app).await;
        browser_respond(app.state(), p.id, None, None, false).unwrap();
        assert_eq!(reply(request).await["error"], "denied");
    }
}
