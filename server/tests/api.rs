//! Интеграционные тесты API этапа 1: аккаунты OPAQUE, устройства, квоты, админ-панель.
//!
//! Нужна отдельная тестовая PostgreSQL, см. server/README.md. База задаётся переменной DATABASE_URL.
//! Тесты, которым нужны нестандартные настройки сервера, работают в отдельной схеме.

use std::str::FromStr;
use std::time::Duration;

use axum::Router;
use axum::body::{Body, Bytes};
use axum::http::{HeaderMap, Method, Request, StatusCode};
use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use http_body_util::BodyExt;
use passmanager_sync_protocol::{opaque, tokens};
use passmanager_sync_server::config::{BlobBackend, Config};
use passmanager_sync_server::settings::{RegistrationMode, Settings};
use passmanager_sync_server::{AppState, db, router, storage::BlobStore};
use serde_json::{Value, json};
use sqlx::PgPool;
use sqlx::postgres::{PgConnectOptions, PgPoolOptions};
use tower::ServiceExt;
use uuid::Uuid;

const DEFAULT_DATABASE_URL: &str = "postgres://passmanager:passmanager@localhost:55432/passmanager";
const PASSWORD: &[u8] = b"correct horse battery staple";

struct TestApp {
    router: Router,
    state: AppState,
    _dir: tempfile::TempDir,
}

async fn pool_for(schema: Option<&str>) -> PgPool {
    let pool = connect_for(schema).await;
    db::migrate(&pool).await.expect("миграции");
    pool
}

async fn connect_for(schema: Option<&str>) -> PgPool {
    let url = std::env::var("DATABASE_URL").unwrap_or_else(|_| DEFAULT_DATABASE_URL.to_string());
    match schema {
        None => db::connect(&url)
            .await
            .expect("Тестовая PostgreSQL недоступна, проверьте DATABASE_URL"),
        Some(schema) => {
            let admin = PgPoolOptions::new()
                .max_connections(1)
                .connect(&url)
                .await
                .expect("Тестовая PostgreSQL недоступна, проверьте DATABASE_URL");
            // Имя схемы задано в коде теста, не приходит извне.
            sqlx::query(sqlx::AssertSqlSafe(format!("DROP SCHEMA IF EXISTS {schema} CASCADE")))
                .execute(&admin)
                .await
                .expect("удаление схемы");
            sqlx::query(sqlx::AssertSqlSafe(format!("CREATE SCHEMA {schema}")))
                .execute(&admin)
                .await
                .expect("создание схемы");
            admin.close().await;

            let options = PgConnectOptions::from_str(&url)
                .expect("строка подключения")
                .options([("search_path", schema)]);
            PgPoolOptions::new()
                .max_connections(5)
                .connect_with(options)
                .await
                .expect("подключение к схеме")
        }
    }
}

#[tokio::test]
async fn account_migration_stops_before_removing_legacy_vaults_and_revisions() {
    let pool = connect_for(Some("pm_legacy")).await;
    sqlx::migrate!("./migrations").run_to(1, &pool).await.unwrap();
    let id = Uuid::new_v4();
    sqlx::query("INSERT INTO vaults (id, current_revision, size, sha256) VALUES ($1, 1, 10, 'hash')")
        .bind(id)
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query(
        "INSERT INTO revisions (vault_id, revision, object_key, sha256, size) VALUES ($1, 1, 'legacy', 'hash', 10)",
    )
    .bind(id)
    .execute(&pool)
    .await
    .unwrap();
    let error = db::migrate(&pool).await.unwrap_err();
    assert!(error.to_string().contains("этапа 0"), "{error}");
    let key: String = sqlx::query_scalar(
        "SELECT object_key FROM revisions JOIN vaults ON vaults.id = revisions.vault_id WHERE vaults.id = $1",
    )
    .bind(id)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(key, "legacy");
}

async fn app_in(schema: Option<&str>) -> TestApp {
    let pool = pool_for(schema).await;
    let dir = tempfile::tempdir().expect("временная папка");
    let config = Config {
        bind: "127.0.0.1:0".parse().expect("адрес"),
        admin_bind: None,
        database_url: String::new(),
        max_blob_bytes: 8 * 1024 * 1024,
        blobs: BlobBackend::Fs {
            root: dir.path().to_path_buf(),
        },
        access_token_ttl: Duration::from_secs(900),
        admin_session_ttl: Duration::from_secs(1800),
        admin_rp_id: "localhost".to_string(),
        admin_rp_origin: "http://localhost:8787".to_string(),
        web_static_dir: dir.path().join("web"),
        admin_static_dir: dir.path().join("admin"),
        public_url: None,
    };
    let state = AppState::new(pool, BlobStore::fs(dir.path()), config)
        .await
        .expect("состояние сервера");
    TestApp {
        router: router(state.clone()),
        state,
        _dir: dir,
    }
}

async fn app() -> TestApp {
    app_in(None).await
}

struct Reply {
    status: StatusCode,
    headers: HeaderMap,
    body: Bytes,
}

impl Reply {
    fn json(&self) -> Value {
        serde_json::from_slice(&self.body)
            .unwrap_or_else(|_| panic!("ответ должен быть JSON: {}", String::from_utf8_lossy(&self.body)))
    }

    fn code(&self) -> &str {
        self.json()["error"]["code"]
            .as_str()
            .unwrap_or_default()
            .to_string()
            .leak()
    }
}

async fn send(router: &Router, method: Method, uri: &str, headers: &[(&str, String)], body: Vec<u8>) -> Reply {
    let mut builder = Request::builder().method(method).uri(uri);
    for (name, value) in headers {
        builder = builder.header(*name, value);
    }
    let request = builder.body(Body::from(body)).expect("запрос");
    let response = router.clone().oneshot(request).await.expect("ответ");
    let status = response.status();
    let headers = response.headers().clone();
    let body = response.into_body().collect().await.expect("тело").to_bytes();
    Reply { status, headers, body }
}

async fn post_json(router: &Router, uri: &str, body: Value) -> Reply {
    send(
        router,
        Method::POST,
        uri,
        &[("content-type", "application/json".into())],
        body.to_string().into_bytes(),
    )
    .await
}

async fn get(router: &Router, uri: &str, token: Option<&str>) -> Reply {
    let headers: Vec<(&str, String)> = token
        .map(|t| vec![("authorization", format!("Bearer {t}"))])
        .unwrap_or_default();
    send(router, Method::GET, uri, &headers, Vec::new()).await
}

fn b64(bytes: &[u8]) -> String {
    STANDARD.encode(bytes)
}

fn sha(data: &[u8]) -> String {
    passmanager_sync_server::api::sha256_hex(data)
}

fn unique_email() -> String {
    format!("{}@example.com", Uuid::new_v4().simple())
}

/// Регистрация по OPAQUE: возвращает ответ сервера на завершающем шаге.
async fn register(app: &TestApp, email: &str, password: &[u8]) -> Reply {
    register_with_key(app, email, password).await.0
}

async fn register_with_key(app: &TestApp, email: &str, password: &[u8]) -> (Reply, [u8; 32]) {
    let (upload, key) = registration_upload(app, email, password).await;
    let response = post_json(
        &app.router,
        "/v1/auth/register/finish",
        json!({ "email": email, "upload": upload, "deviceName": "", "platform": "test" }),
    )
    .await;
    (response, key)
}

async fn registration_upload(app: &TestApp, email: &str, password: &[u8]) -> (String, [u8; 32]) {
    let (request, state) = opaque::client_registration_start(password).expect("старт регистрации");
    let start = post_json(
        &app.router,
        "/v1/auth/register/start",
        json!({ "email": email, "request": b64(&request) }),
    )
    .await;
    assert_eq!(start.status, StatusCode::OK, "{}", String::from_utf8_lossy(&start.body));

    let response = STANDARD
        .decode(start.json()["response"].as_str().expect("response"))
        .expect("base64");
    let result =
        opaque::client_registration_finish(password, &state, &response, email).expect("завершение регистрации");
    let key = passmanager_sync_protocol::meta::metadata_key(&result.export_key);
    (b64(&result.upload), key)
}

/// Вход по OPAQUE: `None` — ответ сервера на первом шаге не получен.
async fn login(app: &TestApp, email: &str, password: &[u8]) -> Reply {
    login_for(app, email, password, false).await
}

async fn login_for(app: &TestApp, email: &str, password: &[u8], web: bool) -> Reply {
    let (request, state) = opaque::client_login_start(password).expect("старт входа");
    let start = post_json(
        &app.router,
        "/v1/auth/login/start",
        json!({ "email": email, "request": b64(&request) }),
    )
    .await;
    assert_eq!(start.status, StatusCode::OK, "{}", String::from_utf8_lossy(&start.body));

    let body = start.json();
    let session_id = body["sessionId"].as_str().expect("sessionId").to_string();
    let response = STANDARD
        .decode(body["response"].as_str().expect("response"))
        .expect("base64");

    // Неверный пароль обнаруживается на стороне клиента: до сервера завершение не доходит.
    let Ok(result) = opaque::client_login_finish(password, &state, &response, email) else {
        return Reply {
            status: StatusCode::UNAUTHORIZED,
            headers: HeaderMap::new(),
            body: Bytes::from_static(b"{\"error\":{\"code\":\"unauthorized\"}}"),
        };
    };
    if web {
        let data = json!({"sessionId":session_id,"finalization":b64(&result.finalization)});
        return send(
            &app.router,
            Method::POST,
            "/account/api/login",
            &[
                ("content-type", "application/json".into()),
                ("x-passmanager-web", "1".into()),
            ],
            data.to_string().into_bytes(),
        )
        .await;
    }
    post_json(
        &app.router,
        "/v1/auth/login/finish",
        json!({ "sessionId": session_id, "finalization": b64(&result.finalization), "deviceName": "", "platform": "test" }),
    )
    .await
}

/// Регистрирует пользователя и возвращает его токен доступа.
async fn account(app: &TestApp) -> (String, String) {
    let email = unique_email();
    let reply = register(app, &email, PASSWORD).await;
    assert_eq!(reply.status, StatusCode::OK, "{}", String::from_utf8_lossy(&reply.body));
    let body = reply.json();
    assert_eq!(body["status"], "authenticated");
    (
        body["accessToken"].as_str().expect("accessToken").to_string(),
        body["deviceToken"].as_str().expect("deviceToken").to_string(),
    )
}

async fn create_vault(app: &TestApp, token: &str, data: &[u8], name: &str) -> String {
    let reply = send(
        &app.router,
        Method::POST,
        "/v1/vaults",
        &[
            ("authorization", format!("Bearer {token}")),
            ("x-content-sha256", sha(data)),
            ("x-vault-name", name.to_string()),
        ],
        data.to_vec(),
    )
    .await;
    assert_eq!(
        reply.status,
        StatusCode::CREATED,
        "{}",
        String::from_utf8_lossy(&reply.body)
    );
    reply.json()["id"].as_str().expect("id").to_string()
}

async fn upload(app: &TestApp, token: &str, vault: &str, data: &[u8], if_match: &str) -> Reply {
    send(
        &app.router,
        Method::PUT,
        &format!("/v1/vaults/{vault}/blob"),
        &[
            ("authorization", format!("Bearer {token}")),
            ("x-content-sha256", sha(data)),
            ("if-match", if_match.to_string()),
        ],
        data.to_vec(),
    )
    .await
}

#[tokio::test]
async fn registration_login_and_refresh() {
    let app = app().await;
    let email = unique_email();

    let registered = register(&app, &email, PASSWORD).await;
    assert_eq!(registered.status, StatusCode::OK);
    let body = registered.json();
    assert_eq!(body["status"], "authenticated");
    assert!(body["accessToken"].is_string() && body["deviceToken"].is_string());

    // Второе устройство входит тем же паролем и получает свои токены.
    let logged_in = login(&app, &email, PASSWORD).await;
    assert_eq!(logged_in.status, StatusCode::OK);
    let second = logged_in.json();
    assert_ne!(second["deviceId"], body["deviceId"]);
    assert_ne!(second["accessToken"], body["accessToken"]);

    // Токен доступа работает; токен устройства обновляет его.
    let vaults = get(&app.router, "/v1/vaults", second["accessToken"].as_str()).await;
    assert_eq!(vaults.status, StatusCode::OK);
    assert_eq!(vaults.json(), json!([]));

    let device_token = second["deviceToken"].as_str().expect("deviceToken").to_string();
    let refreshed = send(
        &app.router,
        Method::POST,
        "/v1/auth/refresh",
        &[("authorization", format!("Bearer {device_token}"))],
        Vec::new(),
    )
    .await;
    assert_eq!(refreshed.status, StatusCode::OK);
    let fresh = refreshed.json()["accessToken"]
        .as_str()
        .expect("accessToken")
        .to_string();
    assert_ne!(fresh, second["accessToken"].as_str().unwrap_or_default());
    assert_eq!(
        get(&app.router, "/v1/vaults", Some(&fresh)).await.status,
        StatusCode::OK
    );

    // Токеном устройства нельзя пользоваться вместо токена доступа.
    assert_eq!(
        get(&app.router, "/v1/vaults", Some(&device_token)).await.status,
        StatusCode::UNAUTHORIZED
    );
}

#[tokio::test]
async fn wrong_password_and_duplicate_email_are_rejected() {
    let app = app().await;
    let email = unique_email();
    assert_eq!(register(&app, &email, PASSWORD).await.status, StatusCode::OK);

    // Неверный пароль: клиент не может завершить вход, сервер сессию не подтверждает.
    let wrong = login(&app, &email, b"wrong password").await;
    assert_eq!(wrong.status, StatusCode::UNAUTHORIZED);

    // Повторная регистрация той же почты (в другом регистре) отклоняется уже на первом шаге.
    let (request, _) = opaque::client_registration_start(PASSWORD).expect("старт регистрации");
    let again = post_json(
        &app.router,
        "/v1/auth/register/start",
        json!({ "email": email.to_uppercase(), "request": b64(&request) }),
    )
    .await;
    assert_eq!(again.status, StatusCode::CONFLICT);
    assert_eq!(again.code(), "conflict");

    // Несуществующий адрес: сервер отвечает как существующему, вход не проходит.
    let unknown = login(&app, &unique_email(), PASSWORD).await;
    assert_eq!(unknown.status, StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn vaults_are_isolated_between_users() {
    let app = app().await;
    let (alice, _) = account(&app).await;
    let (bob, _) = account(&app).await;

    let vault = create_vault(&app, &alice, b"alice secret blob", "enc-name").await;

    // У Боба список пуст, а чужой идентификатор не существует.
    assert_eq!(get(&app.router, "/v1/vaults", Some(&bob)).await.json(), json!([]));
    assert_eq!(
        get(&app.router, &format!("/v1/vaults/{vault}"), Some(&bob))
            .await
            .status,
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        get(&app.router, &format!("/v1/vaults/{vault}/blob"), Some(&bob))
            .await
            .status,
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        upload(&app, &bob, &vault, b"bob overwrite", "1").await.status,
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        send(
            &app.router,
            Method::DELETE,
            &format!("/v1/vaults/{vault}"),
            &[("authorization", format!("Bearer {bob}"))],
            Vec::new()
        )
        .await
        .status,
        StatusCode::NOT_FOUND
    );

    // Алиса видит свою базу; название возвращается как есть (зашифрованное клиентом).
    let own = get(&app.router, &format!("/v1/vaults/{vault}"), Some(&alice)).await;
    assert_eq!(own.status, StatusCode::OK);
    assert_eq!(own.json()["name"], "enc-name");
    assert_eq!(own.json()["revision"], 1);

    // Без токена доступа ничего не отдаётся.
    assert_eq!(
        get(&app.router, "/v1/vaults", None).await.status,
        StatusCode::UNAUTHORIZED
    );
}

#[tokio::test]
async fn revisions_conflicts_and_restore() {
    let app = app().await;
    let (token, _) = account(&app).await;
    let vault = create_vault(&app, &token, b"first", "").await;

    let pushed = upload(&app, &token, &vault, b"second", "1").await;
    assert_eq!(pushed.status, StatusCode::OK);
    assert_eq!(pushed.json()["revision"], 2);

    // Устаревшая ревизия: 409 с текущей ревизией сервера.
    let stale = upload(&app, &token, &vault, b"stale", "1").await;
    assert_eq!(stale.status, StatusCode::CONFLICT);
    assert_eq!(stale.json()["error"]["currentRevision"], 2);

    // Без If-Match загрузка отклоняется.
    let no_condition = send(
        &app.router,
        Method::PUT,
        &format!("/v1/vaults/{vault}/blob"),
        &[
            ("authorization", format!("Bearer {token}")),
            ("x-content-sha256", sha(b"third")),
        ],
        b"third".to_vec(),
    )
    .await;
    assert_eq!(no_condition.status, StatusCode::PRECONDITION_REQUIRED);

    let restored = send(
        &app.router,
        Method::POST,
        &format!("/v1/vaults/{vault}/revisions/1/restore"),
        &[("authorization", format!("Bearer {token}"))],
        Vec::new(),
    )
    .await;
    assert_eq!(restored.status, StatusCode::OK);
    assert_eq!(restored.json()["revision"], 3);

    let blob = get(&app.router, &format!("/v1/vaults/{vault}/blob"), Some(&token)).await;
    assert_eq!(blob.body.as_ref(), b"first");
}

#[tokio::test]
async fn revoked_device_loses_access_immediately() {
    let app = app().await;
    let email = unique_email();
    let first = register(&app, &email, PASSWORD).await.json();
    let second = login(&app, &email, PASSWORD).await.json();

    let first_token = first["accessToken"].as_str().expect("accessToken").to_string();
    let first_device = first["deviceId"].as_str().expect("deviceId").to_string();
    let first_device_token = first["deviceToken"].as_str().expect("deviceToken").to_string();
    let second_token = second["accessToken"].as_str().expect("accessToken").to_string();

    // Со второго устройства отзываем первое.
    let revoked = send(
        &app.router,
        Method::DELETE,
        &format!("/v1/devices/{first_device}"),
        &[("authorization", format!("Bearer {second_token}"))],
        Vec::new(),
    )
    .await;
    assert_eq!(revoked.status, StatusCode::OK);

    // Токен доступа и токен устройства первого устройства больше не работают.
    assert_eq!(
        get(&app.router, "/v1/vaults", Some(&first_token)).await.status,
        StatusCode::UNAUTHORIZED
    );
    let refresh = send(
        &app.router,
        Method::POST,
        "/v1/auth/refresh",
        &[("authorization", format!("Bearer {first_device_token}"))],
        Vec::new(),
    )
    .await;
    assert_eq!(refresh.status, StatusCode::UNAUTHORIZED);
    // Второе устройство продолжает работать.
    assert_eq!(
        get(&app.router, "/v1/vaults", Some(&second_token)).await.status,
        StatusCode::OK
    );
}

#[tokio::test]
async fn account_deletion_removes_data_and_blobs() {
    let app = app().await;
    let (token, _) = account(&app).await;
    let vault = create_vault(&app, &token, b"blob", "").await;
    upload(&app, &token, &vault, b"blob2", "1").await;

    let dir = app.state.config.blobs.clone();
    let BlobBackend::Fs { root } = dir else {
        panic!("ожидалось файловое хранилище")
    };
    let objects = std::fs::read_dir(root.join("vaults").join(&vault))
        .expect("папка базы")
        .count();
    assert_eq!(objects, 2);

    let deleted = send(
        &app.router,
        Method::DELETE,
        "/v1/account",
        &[("authorization", format!("Bearer {token}"))],
        Vec::new(),
    )
    .await;
    assert_eq!(deleted.status, StatusCode::OK);
    assert_eq!(
        get(&app.router, "/v1/vaults", Some(&token)).await.status,
        StatusCode::UNAUTHORIZED
    );
    let leftovers = std::fs::read_dir(root.join("vaults").join(&vault))
        .map(|e| e.count())
        .unwrap_or(0);
    assert_eq!(leftovers, 0, "объекты удалённого аккаунта должны быть удалены");
}

#[tokio::test]
async fn registration_can_be_closed() {
    let app = app_in(Some("pm_closed")).await;
    let mut settings = Settings::load(&app.state.pool).await.expect("настройки");
    settings.registration = RegistrationMode::Closed;
    settings.save(&app.state.pool).await.expect("сохранение");

    let (request, _) = opaque::client_registration_start(PASSWORD).expect("старт регистрации");
    let reply = post_json(
        &app.router,
        "/v1/auth/register/start",
        json!({ "email": unique_email(), "request": b64(&request) }),
    )
    .await;
    assert_eq!(reply.status, StatusCode::FORBIDDEN);
    assert_eq!(reply.code(), "forbidden");

    let config = get(&app.router, "/v1/config", None).await;
    assert_eq!(config.json()["registration"], "closed");
}

#[tokio::test]
async fn email_verification_is_required_when_enabled() {
    let mut app = app_in(Some("pm_verify")).await;
    let (tx, rx) = std::sync::mpsc::channel();
    app.state.mailer = std::sync::Arc::new(passmanager_sync_server::mail::Mailer::Channel(tx));
    app.router = router(app.state.clone());
    let mut settings = Settings::load(&app.state.pool).await.expect("настройки");
    settings.email_verification = true;
    settings.save(&app.state.pool).await.expect("сохранение");

    let email = unique_email();
    let registered = register(&app, &email, PASSWORD).await;
    assert_eq!(registered.status, StatusCode::OK);
    assert_eq!(registered.json()["status"], "verification_required");
    assert!(
        registered.json()["accessToken"].is_null(),
        "токены до подтверждения не выдаются"
    );

    // До подтверждения почты вход не завершается выдачей токенов.
    let logged_in = login(&app, &email, PASSWORD).await;
    assert_eq!(logged_in.json()["status"], "verification_required");
    let (recipient, code) = rx.try_recv().unwrap();
    assert_eq!(recipient, email);
    for _ in 0..5 {
        let wrong = post_json(
            &app.router,
            "/v1/auth/verify",
            json!({ "email": email, "code": "wrong" }),
        )
        .await;
        assert_eq!(wrong.status, StatusCode::BAD_REQUEST);
    }
    let spent = post_json(&app.router, "/v1/auth/verify", json!({"email":email,"code":code})).await;
    assert_eq!(spent.status, StatusCode::BAD_REQUEST);
    let resent = post_json(&app.router, "/v1/auth/verify/resend", json!({"email":email})).await;
    assert_eq!(resent.status, StatusCode::OK);
    let (_, fresh) = rx.try_recv().unwrap();
    let payload = json!({"email":email,"code":fresh});
    assert_eq!(
        post_json(&app.router, "/v1/auth/verify", payload.clone()).await.status,
        StatusCode::OK
    );
    assert_eq!(
        post_json(&app.router, "/v1/auth/verify", payload).await.status,
        StatusCode::BAD_REQUEST
    );
    assert_eq!(login(&app, &email, PASSWORD).await.json()["status"], "authenticated");
}

#[tokio::test]
async fn plan_quotas_limit_vaults_and_revisions() {
    let app = app_in(Some("pm_plans")).await;
    let mut settings = Settings::load(&app.state.pool).await.expect("настройки");
    settings.plans_enabled = true;
    settings.default_plan = "free".to_string();
    settings.save(&app.state.pool).await.expect("сохранение");

    let (token, _) = account(&app).await;
    let account = get(&app.router, "/v1/account", Some(&token)).await.json();
    assert_eq!(account["plan"], "free");
    assert_eq!(account["quotas"]["maxVaults"], 2);

    let first = create_vault(&app, &token, b"one", "").await;
    create_vault(&app, &token, b"two", "").await;
    let third = send(
        &app.router,
        Method::POST,
        "/v1/vaults",
        &[
            ("authorization", format!("Bearer {token}")),
            ("x-content-sha256", sha(b"three")),
        ],
        b"three".to_vec(),
    )
    .await;
    assert_eq!(third.status, StatusCode::FORBIDDEN, "лимит баз тарифа");

    // Бесплатный план хранит 10 последних ревизий.
    for revision in 2..=13 {
        let data = format!("revision {revision}");
        let reply = upload(&app, &token, &first, data.as_bytes(), &(revision - 1).to_string()).await;
        assert_eq!(reply.status, StatusCode::OK, "ревизия {revision}");
    }
    let revisions = get(&app.router, &format!("/v1/vaults/{first}/revisions"), Some(&token))
        .await
        .json();
    let revisions = revisions.as_array().expect("массив");
    assert_eq!(revisions.len(), 10);
    assert_eq!(revisions[0]["revision"], 13);
    assert_eq!(revisions[9]["revision"], 4);
}

#[tokio::test]
async fn admin_api_requires_session_and_csrf_header() {
    let app = app().await;

    // Без сессии администратора панель ничего не отдаёт.
    assert_eq!(
        get(&app.router, "/admin/api/stats", None).await.status,
        StatusCode::UNAUTHORIZED
    );
    assert_eq!(
        get(&app.router, "/admin/api/config", None).await.status,
        StatusCode::UNAUTHORIZED
    );

    // Изменяющий запрос без собственного заголовка отклоняется (защита от CSRF).
    let logout = post_json(&app.router, "/admin/api/auth/logout", json!({})).await;
    assert_eq!(logout.status, StatusCode::FORBIDDEN);
}

#[tokio::test]
async fn admin_registration_begins_with_passkey_challenge() {
    let app = app().await;
    let token = tokens::generate_token();
    let created = db::create_admin(
        &app.state.pool,
        &format!("admin-{}@example.com", Uuid::new_v4().simple()),
        "admin",
        &tokens::hash_token(&token),
        Duration::from_secs(3600),
    )
    .await
    .expect("создание администратора");
    assert!(created);

    // Панель отправляет собственный заголовок на каждом изменяющем запросе.
    let begun = send(
        &app.router,
        Method::POST,
        "/admin/api/auth/register/begin",
        &[
            ("content-type", "application/json".into()),
            ("x-admin-request", "1".into()),
        ],
        json!({ "token": token }).to_string().into_bytes(),
    )
    .await;
    assert_eq!(begun.status, StatusCode::OK, "{}", String::from_utf8_lossy(&begun.body));
    let challenge = begun.json();
    // Вызов может лежать в корне или внутри publicKey — проверяем оба варианта.
    let options = if challenge["publicKey"].is_object() {
        challenge["publicKey"].clone()
    } else {
        challenge.clone()
    };
    assert!(
        options["challenge"].is_string(),
        "ответ содержит вызов WebAuthn: {challenge}"
    );
    assert_eq!(options["rp"]["id"], "localhost", "{challenge}");

    // Чужой токен регистрации не подходит.
    let wrong = send(
        &app.router,
        Method::POST,
        "/admin/api/auth/register/begin",
        &[
            ("content-type", "application/json".into()),
            ("x-admin-request", "1".into()),
        ],
        json!({ "token": tokens::generate_token() }).to_string().into_bytes(),
    )
    .await;
    assert_eq!(wrong.status, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn separate_admin_listener_removes_admin_ui_and_api_from_public_router() {
    let mut app = app().await;
    let dir = &app.state.config.admin_static_dir;
    std::fs::create_dir_all(dir.join("assets")).unwrap();
    std::fs::write(dir.join("index.html"), "<script src='/admin/assets/test.js'></script>").unwrap();
    std::fs::write(dir.join("assets/test.js"), "// bundle").unwrap();
    assert_eq!(get(&app.router, "/admin/", None).await.status, StatusCode::OK);
    let asset = get(&app.router, "/admin/assets/test.js", None).await;
    assert_eq!(asset.status, StatusCode::OK);
    assert!(asset.headers["content-type"].to_str().unwrap().contains("javascript"));
    std::sync::Arc::make_mut(&mut app.state.config).admin_bind = Some("127.0.0.1:0".parse().unwrap());
    let public = router(app.state);
    for path in ["/admin/", "/admin/api/me", "/admin/assets/test.js"] {
        assert_eq!(get(&public, path, None).await.status, StatusCode::NOT_FOUND);
    }
}

#[tokio::test]
#[ignore = "requires a Vite build in ADMIN_TEST_DIST"]
async fn production_admin_assets_have_valid_paths_and_types() {
    let mut app = app().await;
    std::sync::Arc::make_mut(&mut app.state.config).admin_static_dir =
        std::env::var("ADMIN_TEST_DIST").expect("build admin first").into();
    let router = router(app.state);
    let response = get(&router, "/admin/", None).await;
    assert_eq!(response.status, StatusCode::OK);
    let html = String::from_utf8(response.body.to_vec()).unwrap();
    let mut found = [false; 2];
    for path in html.split('"').filter(|s| s.contains("/assets/")) {
        assert!(path.starts_with("/admin/assets/"), "{path}");
        let asset = get(&router, path, None).await;
        assert_eq!(asset.status, StatusCode::OK, "{path}");
        let mime = asset.headers["content-type"].to_str().unwrap();
        if path.ends_with(".js") {
            assert!(mime.contains("javascript"), "{mime}");
            found[0] = true;
        } else if path.ends_with(".css") {
            assert!(mime.starts_with("text/css"), "{mime}");
            found[1] = true;
        }
    }
    assert_eq!(found, [true, true]);
}

async fn web_register(app: &TestApp, payload: &Value) -> Reply {
    send(
        &app.router,
        Method::POST,
        "/account/api/register",
        &[
            ("content-type", "application/json".into()),
            ("x-passmanager-web", "1".into()),
        ],
        payload.to_string().into_bytes(),
    )
    .await
}

#[tokio::test]
async fn web_registration_requires_login_and_leaves_first_device_for_desktop() {
    let app = app_in(Some("pm_web_signup")).await;
    let email = unique_email();
    let (upload, _) = registration_upload(&app, &email, PASSWORD).await;
    let payload = json!({"email":email, "upload":upload});
    let reply = web_register(&app, &payload).await;
    assert_eq!(reply.status, StatusCode::OK);
    assert_eq!(reply.json(), json!({"verificationRequired":false}));
    assert!(!reply.headers.contains_key("set-cookie"));
    assert_eq!(web_register(&app, &payload).await.status, StatusCode::CONFLICT);
    assert_eq!(
        login_for(&app, &email, PASSWORD, true).await.status,
        StatusCode::NO_CONTENT
    );
    let devices: i64 = sqlx::query_scalar("SELECT count(*) FROM devices")
        .fetch_one(&app.state.pool)
        .await
        .unwrap();
    assert_eq!(devices, 0);
    let desktop = login(&app, &email, PASSWORD).await.json();
    assert!(desktop["deviceToken"].is_string());
}

#[tokio::test]
async fn web_registration_rechecks_policy_before_writing() {
    let app = app_in(Some("pm_web_policy")).await;
    let email = unique_email();
    let (upload, _) = registration_upload(&app, &email, PASSWORD).await;
    let payload = json!({"email":email, "upload":upload});
    let missing_header = post_json(&app.router, "/account/api/register", payload.clone()).await;
    assert_eq!(missing_header.status, StatusCode::FORBIDDEN);
    let mut settings = Settings::default();
    settings.features.web_ui = false;
    settings.save(&app.state.pool).await.unwrap();
    assert_eq!(web_register(&app, &payload).await.status, StatusCode::FORBIDDEN);
    settings.features.web_ui = true;
    settings.maintenance = true;
    settings.save(&app.state.pool).await.unwrap();
    assert_eq!(web_register(&app, &payload).await.status, StatusCode::FORBIDDEN);
    settings.maintenance = false;
    for mode in [RegistrationMode::Closed, RegistrationMode::Invite] {
        settings.registration = mode;
        settings.save(&app.state.pool).await.unwrap();
        assert_eq!(web_register(&app, &payload).await.status, StatusCode::FORBIDDEN);
    }
    let users: i64 = sqlx::query_scalar("SELECT count(*) FROM users")
        .fetch_one(&app.state.pool)
        .await
        .unwrap();
    assert_eq!(users, 0);
}

#[tokio::test]
async fn web_registration_verifies_email_before_issuing_session() {
    let mut app = app_in(Some("pm_web_verify")).await;
    let (tx, rx) = std::sync::mpsc::channel();
    app.state.mailer = std::sync::Arc::new(passmanager_sync_server::mail::Mailer::Channel(tx));
    app.router = router(app.state.clone());
    let mut settings = Settings::load(&app.state.pool).await.unwrap();
    settings.email_verification = true;
    settings.save(&app.state.pool).await.unwrap();
    let email = unique_email();
    let (upload, _) = registration_upload(&app, &email, PASSWORD).await;
    let reply = web_register(&app, &json!({"email":email, "upload":upload})).await;
    assert_eq!(reply.json(), json!({"verificationRequired":true}));
    assert!(!reply.headers.contains_key("set-cookie"));
    assert_eq!(rx.try_recv().unwrap().0, email);
    let denied = login_for(&app, &email, PASSWORD, true).await;
    assert_eq!(denied.code(), "verification_required");
    assert!(!denied.headers.contains_key("set-cookie"));
    let resent = post_json(&app.router, "/v1/auth/verify/resend", json!({"email":email})).await;
    assert_eq!(resent.status, StatusCode::OK);
    let (_, code) = rx.try_recv().unwrap();
    let verified = post_json(&app.router, "/v1/auth/verify", json!({"email":email,"code":code})).await;
    assert_eq!(verified.status, StatusCode::OK);
    let session = login_for(&app, &email, PASSWORD, true).await;
    assert_eq!(session.status, StatusCode::NO_CONTENT);
    assert!(session.headers.contains_key("set-cookie"));
}

#[tokio::test]
async fn web_login_is_read_only_scoped_and_does_not_consume_a_device() {
    let app = app_in(Some("pm_web")).await;
    let email = "viewer@example.com";
    let (reply, key) = register_with_key(&app, email, PASSWORD).await;
    let reply = reply.json();
    let access = reply["accessToken"].as_str().unwrap();
    let name = passmanager_sync_protocol::meta::encrypt_name(&key, b"vault", "Рабочая база");
    let vault = create_vault(&app, access, b"private-blob", &name).await;
    let other = account(&app).await;
    create_vault(&app, &other.0, b"second-blob", "another-account").await;

    let login = login_for(&app, email, PASSWORD, true).await;
    assert_eq!(login.status, StatusCode::NO_CONTENT, "{:?}", login.body);
    let cookie = login.headers["set-cookie"].to_str().unwrap();
    for flag in [
        "HttpOnly",
        "SameSite=Strict",
        "Secure",
        "Path=/account/api;",
        "Max-Age=900",
    ] {
        assert!(cookie.contains(flag));
    }
    let cookie = cookie.split(';').next().unwrap();
    let headers = [("cookie", cookie.to_string()), ("x-passmanager-web", "1".to_string())];
    let path = "/account/api/overview";
    assert_eq!(
        send(&app.router, Method::GET, path, &headers[1..], vec![]).await.status,
        StatusCode::UNAUTHORIZED
    );
    let view = send(&app.router, Method::GET, path, &headers, vec![]).await;
    assert_eq!(view.headers["cache-control"], "no-store");
    let data = view.json();
    assert_eq!(data["email"], email);
    assert_eq!(data["devices"].as_array().unwrap().len(), 1);
    assert_eq!(data["vaults"].as_array().unwrap().len(), 1);
    assert_eq!(data["vaults"][0]["name"], name);
    for secret in [
        "another-account",
        "private-blob",
        "deviceToken",
        "accessToken",
        "Рабочая база",
    ] {
        assert!(!data.to_string().contains(secret));
    }
    assert_eq!(
        send(
            &app.router,
            Method::GET,
            &format!("/v1/vaults/{vault}/blob"),
            &headers,
            vec![]
        )
        .await
        .status,
        StatusCode::UNAUTHORIZED
    );
    let logout = "/account/api/logout";
    assert_eq!(
        send(&app.router, Method::POST, logout, &headers[..1], vec![])
            .await
            .status,
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        send(&app.router, Method::POST, logout, &headers, vec![]).await.status,
        StatusCode::NO_CONTENT
    );
    assert_eq!(
        send(&app.router, Method::GET, path, &headers, vec![]).await.status,
        StatusCode::UNAUTHORIZED
    );
}

fn web_cookie(reply: &Reply) -> String {
    assert_eq!(reply.status, StatusCode::NO_CONTENT, "{:?}", reply.body);
    reply.headers["set-cookie"]
        .to_str()
        .unwrap()
        .split(';')
        .next()
        .unwrap()
        .into()
}

async fn web_security_post(app: &TestApp, cookie: &str, path: &str, body: Value) -> Reply {
    send(
        &app.router,
        Method::POST,
        path,
        &[
            ("cookie", cookie.into()),
            ("content-type", "application/json".into()),
            ("x-passmanager-web", "1".into()),
        ],
        body.to_string().into_bytes(),
    )
    .await
}

async fn security_proof(app: &TestApp, cookie: &str, email: &str, action: Value) -> Value {
    let (request, state) = opaque::client_login_start(PASSWORD).unwrap();
    let start = web_security_post(
        app,
        cookie,
        "/account/api/security/start",
        json!({"request":b64(&request),"action":action}),
    )
    .await;
    assert_eq!(start.status, StatusCode::OK, "{:?}", start.body);
    let response = start.json();
    let data = STANDARD.decode(response["response"].as_str().unwrap()).unwrap();
    let result = opaque::client_login_finish(PASSWORD, &state, &data, email).unwrap();
    json!({"challengeId":response["challengeId"],"finalization":b64(&result.finalization)})
}

async fn web_overview(app: &TestApp, cookie: &str) -> Reply {
    send(
        &app.router,
        Method::GET,
        "/account/api/overview",
        &[("cookie", cookie.into()), ("x-passmanager-web", "1".into())],
        vec![],
    )
    .await
}

#[tokio::test]
async fn web_login_history_is_limited_to_own_successful_authentications() {
    let app = app_in(Some("pm_web_login_history")).await;
    let email = unique_email();
    let registered = register(&app, &email, PASSWORD).await.json();
    let user_id: Uuid = serde_json::from_value(registered["userId"].clone()).unwrap();
    assert_eq!(login(&app, &email, PASSWORD).await.status, StatusCode::OK);
    let cookie = web_cookie(&login_for(&app, &email, PASSWORD, true).await);
    let initial = web_overview(&app, &cookie).await.json();
    let history = initial["logins"].as_array().unwrap();
    assert_eq!(history.len(), 2);
    assert_eq!(history[0]["type"], "web");
    assert_eq!(history[1]["type"], "app");

    // Более новые события других пользователей и других видов не должны
    // вытеснять собственные входы из десяти возвращаемых записей.
    let other = register(&app, &unique_email(), PASSWORD).await.json();
    let other_id: Uuid = serde_json::from_value(other["userId"].clone()).unwrap();
    for (actor, event) in [
        (other_id, "auth.login"),
        (other_id, "web.login"),
        (user_id, "auth.login_failed"),
        (user_id, "web.security_failed"),
        (user_id, "web.device_revoke"),
    ] {
        sqlx::query(
            "INSERT INTO audit_log (user_id, action, details, created_at)
             VALUES ($1, $2, $3, now() + interval '1 day')",
        )
        .bind(actor)
        .bind(event)
        .bind(json!({"private":"never-disclose-event"}))
        .execute(&app.state.pool)
        .await
        .unwrap();
    }
    for index in 1..=12_i64 {
        sqlx::query(
            "INSERT INTO audit_log (user_id, action, details, created_at)
             VALUES ($1, $2, $3, now() + make_interval(secs => $4))",
        )
        .bind(user_id)
        .bind(if index % 2 == 0 { "auth.login" } else { "web.login" })
        .bind(json!({"private":"never-disclose-details"}))
        .bind(index * 60)
        .execute(&app.state.pool)
        .await
        .unwrap();
    }
    let reply = web_overview(&app, &cookie).await;
    assert_eq!(reply.status, StatusCode::OK);
    let payload = reply.json();
    let history = payload["logins"].as_array().unwrap();
    assert_eq!(history.len(), 10);
    for (index, item) in history.iter().enumerate() {
        assert_eq!(item["type"], if index % 2 == 0 { "app" } else { "web" });
        assert_eq!(item.as_object().unwrap().len(), 2);
        assert!(item["date"].is_string());
    }
    assert!(history.windows(2).all(|pair| {
        let newer = chrono::DateTime::parse_from_rfc3339(pair[0]["date"].as_str().unwrap()).unwrap();
        let older = chrono::DateTime::parse_from_rfc3339(pair[1]["date"].as_str().unwrap()).unwrap();
        newer > older
    }));
    assert!(!payload.to_string().contains("never-disclose"));
}

#[tokio::test]
async fn web_security_reauth_is_one_time_scoped_and_revokes_own_devices_only() {
    let app = app_in(Some("pm_web_security")).await;
    let mut settings = Settings::default();
    settings.rate_limits.auth_per_minute = 100;
    settings.save(&app.state.pool).await.unwrap();
    let email = unique_email();
    let first = register(&app, &email, PASSWORD).await.json();
    let second = login(&app, &email, PASSWORD).await.json();
    let other_email = unique_email();
    let other = register(&app, &other_email, PASSWORD).await.json();
    let a = web_cookie(&login_for(&app, &email, PASSWORD, true).await);
    let b = web_cookie(&login_for(&app, &email, PASSWORD, true).await);
    let c = web_cookie(&login_for(&app, &other_email, PASSWORD, true).await);
    let overview = web_overview(&app, &a).await.json();
    assert_eq!(overview["devices"].as_array().unwrap().len(), 2);
    assert_eq!(overview["devices"][0]["id"], first["deviceId"]);
    let route = "/account/api/security/finish";
    let action = json!({"type":"revokeDevice","id":first["deviceId"]});

    let proof = security_proof(&app, &a, &email, action.clone()).await;
    // Ни другая учётная запись, ни другая сессия того же пользователя не подходят.
    for cookie in [&b, &c] {
        assert_eq!(
            web_security_post(&app, cookie, route, proof.clone()).await.status,
            StatusCode::BAD_REQUEST
        );
    }
    assert_eq!(
        post_json(&app.router, route, proof.clone()).await.status,
        StatusCode::FORBIDDEN
    );
    let invalid = web_security_post(
        &app,
        &a,
        route,
        json!({
            "challengeId":proof["challengeId"], "finalization":b64(&[0_u8; 64])
        }),
    )
    .await;
    assert_eq!(invalid.status, StatusCode::UNAUTHORIZED);
    // Даже некорректный ответ расходует вызов.
    assert_eq!(
        web_security_post(&app, &a, route, proof).await.status,
        StatusCode::BAD_REQUEST
    );
    assert_eq!(
        get(&app.router, "/v1/vaults", first["accessToken"].as_str())
            .await
            .status,
        StatusCode::OK
    );

    let foreign = security_proof(&app, &a, &email, json!({"type":"revokeDevice","id":other["deviceId"]})).await;
    assert_eq!(
        web_security_post(&app, &a, route, foreign).await.status,
        StatusCode::NOT_FOUND
    );
    let proof = security_proof(&app, &a, &email, action).await;
    let revoked = web_security_post(&app, &a, route, proof.clone()).await;
    assert_eq!(revoked.status, StatusCode::NO_CONTENT);
    assert!(!revoked.headers.contains_key("set-cookie"));
    assert_eq!(
        web_security_post(&app, &a, route, proof).await.status,
        StatusCode::BAD_REQUEST
    );
    assert_eq!(
        get(&app.router, "/v1/vaults", first["accessToken"].as_str())
            .await
            .status,
        StatusCode::UNAUTHORIZED
    );
    assert_eq!(
        get(&app.router, "/v1/vaults", second["accessToken"].as_str())
            .await
            .status,
        StatusCode::OK
    );
    let refresh = send(
        &app.router,
        Method::POST,
        "/v1/auth/refresh",
        &[(
            "authorization",
            format!("Bearer {}", first["deviceToken"].as_str().unwrap()),
        )],
        vec![],
    )
    .await;
    assert_eq!(refresh.status, StatusCode::UNAUTHORIZED);
    let proof = security_proof(&app, &a, &email, json!({"type":"revokeDevices"})).await;
    assert_eq!(
        web_security_post(&app, &a, route, proof).await.status,
        StatusCode::NO_CONTENT
    );
    assert_eq!(web_overview(&app, &a).await.json()["devices"], json!([]));
    assert_eq!(
        get(&app.router, "/v1/vaults", second["accessToken"].as_str())
            .await
            .status,
        StatusCode::UNAUTHORIZED
    );
    assert_eq!(
        get(&app.router, "/v1/vaults", other["accessToken"].as_str())
            .await
            .status,
        StatusCode::OK
    );

    let audit: Vec<String> = sqlx::query_scalar(
        "SELECT action FROM audit_log WHERE action IN ('web.device_revoke', 'web.devices_revoke') ORDER BY id",
    )
    .fetch_all(&app.state.pool)
    .await
    .unwrap();
    assert_eq!(audit, ["web.device_revoke", "web.devices_revoke"]);
}

#[tokio::test]
async fn web_logout_all_invalidates_only_web_sessions_and_expired_challenges() {
    let app = app_in(Some("pm_web_logout_all")).await;
    let email = unique_email();
    let device = register(&app, &email, PASSWORD).await.json();
    let other_email = unique_email();
    register(&app, &other_email, PASSWORD).await;
    let a = web_cookie(&login_for(&app, &email, PASSWORD, true).await);
    let b = web_cookie(&login_for(&app, &email, PASSWORD, true).await);
    let c = web_cookie(&login_for(&app, &other_email, PASSWORD, true).await);
    let route = "/account/api/security/finish";

    let proof = security_proof(&app, &a, &email, json!({"type":"logoutAll"})).await;
    sqlx::query("UPDATE web_security_challenges SET expires_at = now() - interval '1 second'")
        .execute(&app.state.pool)
        .await
        .unwrap();
    assert_eq!(
        web_security_post(&app, &a, route, proof).await.status,
        StatusCode::BAD_REQUEST
    );
    db::delete_expired_tokens(&app.state.pool).await.unwrap();
    let remaining: i64 = sqlx::query_scalar("SELECT count(*) FROM web_security_challenges")
        .fetch_one(&app.state.pool)
        .await
        .unwrap();
    assert_eq!(remaining, 0);

    let proof = security_proof(&app, &a, &email, json!({"type":"logoutAll"})).await;
    let reply = web_security_post(&app, &a, route, proof).await;
    assert_eq!(reply.status, StatusCode::NO_CONTENT);
    assert!(reply.headers["set-cookie"].to_str().unwrap().contains("Max-Age=0"));
    for cookie in [&a, &b] {
        assert_eq!(web_overview(&app, cookie).await.status, StatusCode::UNAUTHORIZED);
    }
    assert_eq!(web_overview(&app, &c).await.status, StatusCode::OK);
    assert_eq!(
        get(&app.router, "/v1/vaults", device["accessToken"].as_str())
            .await
            .status,
        StatusCode::OK
    );
}

#[tokio::test]
async fn admin_can_toggle_web_ui_but_viewer_and_future_features_are_rejected() {
    let app = app_in(Some("pm_admin_web_ui")).await;
    let email = unique_email();
    register(&app, &email, PASSWORD).await;
    let cookie = web_cookie(&login_for(&app, &email, PASSWORD, true).await);
    let proof = security_proof(&app, &cookie, &email, json!({"type":"logoutAll"})).await;
    let mut settings = Settings::default();
    settings.features.web_ui = false;
    let mut admin_headers = Vec::new();
    for role in ["viewer", "operator"] {
        let id = Uuid::new_v4();
        sqlx::query("INSERT INTO admin_users (id, email, role) VALUES ($1, $2, $3)")
            .bind(id)
            .bind(format!("{role}@example.com"))
            .bind(role)
            .execute(&app.state.pool)
            .await
            .unwrap();
        let token = tokens::generate_token();
        db::create_admin_session(
            &app.state.pool,
            &tokens::hash_token(&token),
            id,
            Duration::from_secs(60),
        )
        .await
        .unwrap();
        admin_headers.push([
            ("cookie", format!("admin_session={token}")),
            ("x-admin-request", "1".into()),
            ("content-type", "application/json".into()),
        ]);
    }
    let body = serde_json::to_vec(&settings).unwrap();
    let path = "/admin/api/config";
    assert_eq!(
        send(&app.router, Method::PUT, path, &admin_headers[0], body.clone())
            .await
            .status,
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        send(&app.router, Method::PUT, path, &admin_headers[1], body)
            .await
            .status,
        StatusCode::OK
    );
    assert_eq!(web_overview(&app, &cookie).await.status, StatusCode::FORBIDDEN);
    assert_eq!(
        web_security_post(&app, &cookie, "/account/api/security/finish", proof)
            .await
            .status,
        StatusCode::FORBIDDEN
    );

    settings.features.web_ui = true;
    settings.features.two_factor = true;
    assert_eq!(
        send(
            &app.router,
            Method::PUT,
            path,
            &admin_headers[1],
            serde_json::to_vec(&settings).unwrap()
        )
        .await
        .status,
        StatusCode::BAD_REQUEST
    );
    assert!(!Settings::load(&app.state.pool).await.unwrap().features.web_ui);
    settings.features.two_factor = false;
    assert_eq!(
        send(
            &app.router,
            Method::PUT,
            path,
            &admin_headers[1],
            serde_json::to_vec(&settings).unwrap()
        )
        .await
        .status,
        StatusCode::OK
    );
    assert_eq!(
        get(&app.router, "/v1/config", None).await.json()["features"]["webUi"],
        true
    );
    assert_eq!(web_overview(&app, &cookie).await.status, StatusCode::OK);
}

#[tokio::test]
async fn expired_web_session_is_rejected_before_background_cleanup() {
    let app = app_in(Some("pm_web_expired")).await;
    let email = unique_email();
    register(&app, &email, PASSWORD).await;
    let login = login_for(&app, &email, PASSWORD, true).await;
    let cookie = login.headers["set-cookie"].to_str().unwrap().split(';').next().unwrap();
    let headers = [("cookie", cookie.to_string()), ("x-passmanager-web", "1".into())];
    let path = "/account/api/overview";
    let mut cross_site = headers.to_vec();
    cross_site.push(("sec-fetch-site", "cross-site".into()));
    assert_eq!(
        send(&app.router, Method::GET, path, &cross_site, vec![]).await.status,
        StatusCode::FORBIDDEN
    );
    sqlx::query("UPDATE web_sessions SET expires_at = now() - interval '1 minute'")
        .execute(&app.state.pool)
        .await
        .unwrap();
    assert_eq!(
        send(&app.router, Method::GET, path, &headers, vec![]).await.status,
        StatusCode::UNAUTHORIZED
    );
    db::delete_expired_tokens(&app.state.pool).await.unwrap();
    let remaining: i64 = sqlx::query_scalar("SELECT count(*) FROM web_sessions")
        .fetch_one(&app.state.pool)
        .await
        .unwrap();
    assert_eq!(remaining, 0);
}

#[tokio::test]
async fn web_login_respects_disabled_ui_and_email_verification() {
    let app = app_in(Some("pm_web_disabled")).await;
    let email = unique_email();
    register(&app, &email, PASSWORD).await;
    let mut settings = Settings::default();
    settings.features.web_ui = false;
    settings.save(&app.state.pool).await.unwrap();
    let reply = login_for(&app, &email, PASSWORD, true).await;
    assert_eq!(reply.status, StatusCode::FORBIDDEN);
    assert!(!reply.headers.contains_key("set-cookie"));
    settings.features.web_ui = true;
    settings.email_verification = true;
    settings.save(&app.state.pool).await.unwrap();
    sqlx::query("UPDATE users SET email_verified=false")
        .execute(&app.state.pool)
        .await
        .unwrap();
    let reply = login_for(&app, &email, PASSWORD, true).await;
    assert_eq!(reply.status, StatusCode::FORBIDDEN);
    assert!(!reply.headers.contains_key("set-cookie"));
}

#[tokio::test]
#[ignore = "requires a Vite build in WEB_TEST_DIST"]
async fn public_site_serves_only_its_pages_and_assets_even_with_separate_admin() {
    let mut app = app().await;
    let config = std::sync::Arc::make_mut(&mut app.state.config);
    config.web_static_dir = std::env::var("WEB_TEST_DIST").expect("build web first").into();
    config.admin_bind = Some("127.0.0.1:0".parse().unwrap());
    let assets = config.web_static_dir.join("assets");
    let router = router(app.state);
    for path in ["/", "/account/"] {
        let page = get(&router, path, None).await;
        assert_eq!(page.status, StatusCode::OK);
        let csp = page.headers["content-security-policy"].to_str().unwrap();
        assert!(csp.contains("frame-ancestors 'none'") && !csp.contains("unsafe-inline"));
        let html = String::from_utf8(page.body.to_vec()).unwrap();
        assert!(html.contains("src=\"/assets/"));
        for url in html.split('"').filter(|s| s.starts_with("/assets/")) {
            assert_eq!(get(&router, url, None).await.status, StatusCode::OK);
        }
    }
    let wasm = std::fs::read_dir(assets)
        .unwrap()
        .flatten()
        .map(|file| file.file_name().to_string_lossy().into_owned())
        .find(|s| s.ends_with(".wasm"))
        .unwrap();
    let module = get(&router, &format!("/assets/{wasm}"), None).await;
    assert_eq!(module.headers["content-type"], "application/wasm");
    assert!(module.body.starts_with(b"\0asm"));
    for path in ["/v1/unknown", "/admin/", "/account/api/unknown", "/web/auth/Cargo.toml"] {
        assert_eq!(get(&router, path, None).await.status, StatusCode::NOT_FOUND);
    }
}
