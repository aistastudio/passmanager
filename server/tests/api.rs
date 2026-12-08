//! Интеграционные тесты API сервера. Нужен Postgres:
//! `docker compose up -d postgres`. База задаётся переменной DATABASE_URL.

use axum::Router;
use axum::body::{Body, Bytes};
use axum::http::{HeaderMap, Method, Request, StatusCode};
use http_body_util::BodyExt;
use passmanager_sync_server::config::{BlobBackend, Config};
use passmanager_sync_server::{AppState, api, db, storage::BlobStore};
use tower::ServiceExt;

const TOKEN: &str = "test-shared-token-0123456789";
const DEFAULT_DATABASE_URL: &str = "postgres://passmanager:passmanager@localhost:55432/passmanager";

struct TestApp {
    router: Router,
    _dir: tempfile::TempDir,
}

async fn app() -> TestApp {
    let url = std::env::var("DATABASE_URL").unwrap_or_else(|_| DEFAULT_DATABASE_URL.to_string());
    let pool = db::connect(&url)
        .await
        .expect("Postgres недоступен: запустите docker compose up -d postgres");
    db::migrate(&pool).await.expect("миграции");

    let dir = tempfile::tempdir().expect("временная папка");
    let config = Config {
        bind: "127.0.0.1:0".parse().expect("адрес"),
        database_url: url,
        shared_token: TOKEN.to_string(),
        max_blob_bytes: 1024 * 1024,
        blobs: BlobBackend::Fs {
            root: dir.path().to_path_buf(),
        },
    };
    let state = AppState::new(pool, BlobStore::fs(dir.path()), config);
    TestApp {
        router: api::router(state),
        _dir: dir,
    }
}

fn sha(data: &[u8]) -> String {
    api::sha256_hex(data)
}

struct Reply {
    status: StatusCode,
    headers: HeaderMap,
    body: Bytes,
}

impl Reply {
    fn json(&self) -> serde_json::Value {
        serde_json::from_slice(&self.body).expect("ответ должен быть JSON")
    }

    fn header(&self, name: &str) -> String {
        self.headers
            .get(name)
            .and_then(|value| value.to_str().ok())
            .unwrap_or_default()
            .to_string()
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

fn auth() -> (&'static str, String) {
    ("authorization", format!("Bearer {TOKEN}"))
}

fn sha_header(data: &[u8]) -> (&'static str, String) {
    ("x-content-sha256", sha(data))
}

/// Создаёт базу и возвращает её идентификатор.
async fn create_vault(app: &TestApp, data: &[u8]) -> String {
    let reply = send(
        &app.router,
        Method::POST,
        "/v1/vaults",
        &[auth(), sha_header(data), ("x-vault-name", "%D0%A2%D0%B5%D1%81%D1%82".into())],
        data.to_vec(),
    )
    .await;
    assert_eq!(reply.status, StatusCode::CREATED, "тело: {:?}", String::from_utf8_lossy(&reply.body));
    reply.json()["id"].as_str().expect("id").to_string()
}

#[tokio::test]
async fn health_and_config_are_public() {
    let app = app().await;

    let health = send(&app.router, Method::GET, "/v1/health", &[], Vec::new()).await;
    assert_eq!(health.status, StatusCode::OK);
    assert_eq!(health.json()["status"], "ok");

    let config = send(&app.router, Method::GET, "/v1/config", &[], Vec::new()).await;
    assert_eq!(config.status, StatusCode::OK);
    assert_eq!(config.json()["apiVersion"], 1);
    assert_eq!(config.json()["accounts"], false);
}

#[tokio::test]
async fn vault_routes_require_token() {
    let app = app().await;


    let no_token = send(&app.router, Method::GET, "/v1/vaults", &[], Vec::new()).await;
    assert_eq!(no_token.status, StatusCode::UNAUTHORIZED);
    assert_eq!(no_token.json()["error"]["code"], "unauthorized");

    let wrong = send(
        &app.router,
        Method::GET,
        "/v1/vaults",
        &[("authorization", "Bearer wrong-token-value-000".into())],
        Vec::new(),
    )
    .await;
    assert_eq!(wrong.status, StatusCode::UNAUTHORIZED);

    let ok = send(&app.router, Method::GET, "/v1/vaults", &[auth()], Vec::new()).await;
    assert_eq!(ok.status, StatusCode::OK);
}

#[tokio::test]
async fn create_list_and_read_vault() {
    let app = app().await;
    let data = b"first revision bytes";
    let id = create_vault(&app, data).await;

    let list = send(&app.router, Method::GET, "/v1/vaults", &[auth()], Vec::new()).await;
    assert_eq!(list.status, StatusCode::OK);
    let vaults = list.json();
    let created = vaults
        .as_array()
        .expect("массив")
        .iter()
        .find(|vault| vault["id"] == id.as_str())
        .expect("созданная база в списке");
    assert_eq!(created["revision"], 1);
    assert_eq!(created["name"], "Тест");
    assert_eq!(created["sha256"], sha(data));

    let meta = send(&app.router, Method::GET, &format!("/v1/vaults/{id}"), &[auth()], Vec::new()).await;
    assert_eq!(meta.status, StatusCode::OK);
    assert_eq!(meta.json()["size"], data.len() as i64);

    let blob = send(&app.router, Method::GET, &format!("/v1/vaults/{id}/blob"), &[auth()], Vec::new()).await;
    assert_eq!(blob.status, StatusCode::OK);
    assert_eq!(blob.body.as_ref(), data);
    assert_eq!(blob.header("x-revision"), "1");
    assert_eq!(blob.header("x-content-sha256"), sha(data));

    let missing = send(
        &app.router,
        Method::GET,
        "/v1/vaults/00000000-0000-4000-8000-000000000000",
        &[auth()],
        Vec::new(),
    )
    .await;
    assert_eq!(missing.status, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn put_without_if_match_is_rejected() {
    let app = app().await;
    let data = b"first";
    let id = create_vault(&app, data).await;
    let next = b"second";

    let reply = send(
        &app.router,
        Method::PUT,
        &format!("/v1/vaults/{id}/blob"),
        &[auth(), sha_header(next)],
        next.to_vec(),
    )
    .await;
    assert_eq!(reply.status, StatusCode::PRECONDITION_REQUIRED);
    assert_eq!(reply.json()["error"]["code"], "precondition_required");
}

#[tokio::test]
async fn put_with_current_revision_creates_next() {
    let app = app().await;
    let id = create_vault(&app, b"first").await;
    let next = b"second";

    let reply = send(
        &app.router,
        Method::PUT,
        &format!("/v1/vaults/{id}/blob"),
        &[
            auth(),
            sha_header(next),
            ("if-match", "1".into()),
            ("x-device-id", "macbook".into()),
        ],
        next.to_vec(),
    )
    .await;
    assert_eq!(reply.status, StatusCode::OK, "тело: {:?}", String::from_utf8_lossy(&reply.body));
    assert_eq!(reply.json()["revision"], 2);
    assert_eq!(reply.json()["sha256"], sha(next));

    let blob = send(&app.router, Method::GET, &format!("/v1/vaults/{id}/blob"), &[auth()], Vec::new()).await;
    assert_eq!(blob.body.as_ref(), next);
}

#[tokio::test]
async fn stale_revision_returns_conflict_with_current() {
    let app = app().await;
    let id = create_vault(&app, b"first").await;

    let second = b"second";
    let ok = send(
        &app.router,
        Method::PUT,
        &format!("/v1/vaults/{id}/blob"),
        &[auth(), sha_header(second), ("if-match", "1".into())],
        second.to_vec(),
    )
    .await;
    assert_eq!(ok.status, StatusCode::OK);

    let stale = b"stale local";
    let conflict = send(
        &app.router,
        Method::PUT,
        &format!("/v1/vaults/{id}/blob"),
        &[auth(), sha_header(stale), ("if-match", "1".into())],
        stale.to_vec(),
    )
    .await;
    assert_eq!(conflict.status, StatusCode::CONFLICT);
    assert_eq!(conflict.json()["error"]["code"], "conflict");
    assert_eq!(conflict.json()["error"]["currentRevision"], 2);

    // Проигравшая загрузка не должна была попасть в историю.
    let revisions = send(
        &app.router,
        Method::GET,
        &format!("/v1/vaults/{id}/revisions"),
        &[auth()],
        Vec::new(),
    )
    .await;
    let revisions = revisions.json();
    assert_eq!(revisions.as_array().expect("массив").len(), 2);
    assert_eq!(revisions[0]["revision"], 2);
    assert_eq!(revisions[0]["sha256"], sha(second));
}

#[tokio::test]
async fn concurrent_puts_with_same_revision_leave_one_winner() {
    let app = app().await;
    let id = create_vault(&app, b"first").await;
    let uri = format!("/v1/vaults/{id}/blob");

    let first = b"device a";
    let second = b"device b";
    let headers_a = [auth(), sha_header(first), ("if-match", "1".into())];
    let headers_b = [auth(), sha_header(second), ("if-match", "1".into())];
    let (a, b) = tokio::join!(
        send(&app.router, Method::PUT, &uri, &headers_a, first.to_vec()),
        send(&app.router, Method::PUT, &uri, &headers_b, second.to_vec()),
    );

    let statuses = [a.status, b.status];
    assert_eq!(statuses.iter().filter(|s| **s == StatusCode::OK).count(), 1);
    assert_eq!(statuses.iter().filter(|s| **s == StatusCode::CONFLICT).count(), 1);

    // В хранилище не должно остаться объекта проигравшей загрузки.
    let objects = std::fs::read_dir(app._dir.path().join("vaults").join(&id))
        .expect("папка базы")
        .count();
    assert_eq!(objects, 2, "ожидались ровно два объекта: ревизия 1 и победитель");

    let meta = send(&app.router, Method::GET, &format!("/v1/vaults/{id}"), &[auth()], Vec::new()).await;
    assert_eq!(meta.json()["revision"], 2);
}

#[tokio::test]
async fn checksum_mismatch_is_rejected() {
    let app = app().await;
    let data = b"real body";

    let reply = send(
        &app.router,
        Method::POST,
        "/v1/vaults",
        &[auth(), ("x-content-sha256", sha(b"other body"))],
        data.to_vec(),
    )
    .await;
    assert_eq!(reply.status, StatusCode::BAD_REQUEST);

    let no_header = send(&app.router, Method::POST, "/v1/vaults", &[auth()], data.to_vec()).await;
    assert_eq!(no_header.status, StatusCode::BAD_REQUEST);
}

#[tokio::test]
async fn empty_and_oversized_bodies_are_rejected() {
    let app = app().await;

    let empty = send(
        &app.router,
        Method::POST,
        "/v1/vaults",
        &[auth(), sha_header(b"")],
        Vec::new(),
    )
    .await;
    assert_eq!(empty.status, StatusCode::BAD_REQUEST);

    // Лимит тела в тестовом приложении — 1 МиБ плюс запас на заголовки.
    let big = vec![7u8; 2 * 1024 * 1024];
    let oversized = send(
        &app.router,
        Method::POST,
        "/v1/vaults",
        &[auth(), sha_header(&big)],
        big,
    )
    .await;
    assert_eq!(oversized.status, StatusCode::PAYLOAD_TOO_LARGE);
}

#[tokio::test]
async fn revisions_restore_and_delete() {
    let app = app().await;
    let first = b"revision one";
    let id = create_vault(&app, first).await;

    let second = b"revision two";
    let pushed = send(
        &app.router,
        Method::PUT,
        &format!("/v1/vaults/{id}/blob"),
        &[auth(), sha_header(second), ("if-match", "1".into())],
        second.to_vec(),
    )
    .await;
    assert_eq!(pushed.status, StatusCode::OK);

    let old = send(
        &app.router,
        Method::GET,
        &format!("/v1/vaults/{id}/blob?revision=1"),
        &[auth()],
        Vec::new(),
    )
    .await;
    assert_eq!(old.status, StatusCode::OK);
    assert_eq!(old.body.as_ref(), first);
    assert_eq!(old.header("x-revision"), "1");

    let unknown = send(
        &app.router,
        Method::GET,
        &format!("/v1/vaults/{id}/blob?revision=99"),
        &[auth()],
        Vec::new(),
    )
    .await;
    assert_eq!(unknown.status, StatusCode::NOT_FOUND);

    let restored = send(
        &app.router,
        Method::POST,
        &format!("/v1/vaults/{id}/revisions/1/restore"),
        &[auth(), ("x-device-id", "phone".into())],
        Vec::new(),
    )
    .await;
    assert_eq!(restored.status, StatusCode::OK);
    assert_eq!(restored.json()["revision"], 3);
    assert_eq!(restored.json()["sha256"], sha(first));

    let revisions = send(
        &app.router,
        Method::GET,
        &format!("/v1/vaults/{id}/revisions"),
        &[auth()],
        Vec::new(),
    )
    .await;
    let revisions = revisions.json();
    assert_eq!(revisions.as_array().expect("массив").len(), 3);
    assert_eq!(revisions[0]["restoredFrom"], 1);
    assert_eq!(revisions[0]["deviceId"], "phone");

    let current = send(&app.router, Method::GET, &format!("/v1/vaults/{id}/blob"), &[auth()], Vec::new()).await;
    assert_eq!(current.body.as_ref(), first);

    let deleted = send(
        &app.router,
        Method::DELETE,
        &format!("/v1/vaults/{id}"),
        &[auth()],
        Vec::new(),
    )
    .await;
    assert_eq!(deleted.status, StatusCode::NO_CONTENT);

    let gone = send(&app.router, Method::GET, &format!("/v1/vaults/{id}"), &[auth()], Vec::new()).await;
    assert_eq!(gone.status, StatusCode::NOT_FOUND);
    // Пустая папка базы может остаться, но объектов в ней быть не должно.
    let leftovers = std::fs::read_dir(app._dir.path().join("vaults").join(&id))
        .map(|entries| entries.count())
        .unwrap_or(0);
    assert_eq!(leftovers, 0, "объекты удалённой базы должны быть удалены");
}

#[tokio::test]
async fn force_put_appends_without_precondition() {
    let app = app().await;
    let id = create_vault(&app, b"first").await;

    let reply = send(
        &app.router,
        Method::PUT,
        &format!("/v1/vaults/{id}/blob"),
        &[auth(), sha_header(b"forced"), ("if-match", "*".into())],
        b"forced".to_vec(),
    )
    .await;
    assert_eq!(reply.status, StatusCode::OK);
    assert_eq!(reply.json()["revision"], 2);
}
