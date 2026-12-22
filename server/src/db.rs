//! Слой метаданных: Postgres. Блобы здесь не хранятся — только ключи объектов.
//!
//! Все запросы к базам и устройствам ограничены владельцем: идентификатора
//! чужого пользователя недостаточно, чтобы получить доступ.

use std::time::Duration;

use chrono::{DateTime, Utc};
use sqlx::postgres::PgPoolOptions;
use sqlx::{PgPool, Row};
use uuid::Uuid;

use crate::settings::Quotas;

pub type DbResult<T> = Result<T, sqlx::Error>;

pub async fn connect(database_url: &str) -> DbResult<PgPool> {
    PgPoolOptions::new()
        .max_connections(10)
        .acquire_timeout(Duration::from_secs(10))
        .connect(database_url)
        .await
}

pub async fn migrate(pool: &PgPool) -> Result<(), sqlx::migrate::MigrateError> {
    // У уже обновлённых серверов SQLx проверяет контрольную сумму 0002.
    // Сохраняем миграцию неизменной, но не допускаем её DELETE на данных этапа 0.
    let migrator = sqlx::migrate!("./migrations");
    migrator.run_to(1, pool).await?;
    let accounts: bool =
        sqlx::query_scalar("SELECT EXISTS (SELECT 1 FROM _sqlx_migrations WHERE version = 2 AND success)")
            .fetch_one(pool)
            .await?;
    if accounts {
        return migrator.run(pool).await;
    }

    // Не даём старому серверу добавить базу между проверкой и миграцией.
    let mut tx = pool.begin().await?;
    sqlx::query("LOCK TABLE vaults IN SHARE ROW EXCLUSIVE MODE")
        .execute(&mut *tx)
        .await?;
    let populated: bool = sqlx::query_scalar("SELECT EXISTS (SELECT 1 FROM vaults)")
        .fetch_one(&mut *tx)
        .await?;
    if populated {
        tx.rollback().await?;
        return Err(sqlx::Error::Protocol(
            "Обновление остановлено. В базе этапа 0 есть хранилища без владельца. Сохраните их и используйте отдельную БД для сервера с аккаунтами.".into(),
        ).into());
    }
    migrator.run(&mut *tx).await?;
    tx.commit().await?;
    Ok(())
}

// --- Пользователи ---

#[derive(Debug, Clone)]
pub struct User {
    pub id: Uuid,
    pub email_hash: Vec<u8>,
    pub email_encrypted: String,
    pub opaque_registration: Vec<u8>,
    pub email_verified: bool,
    pub status: String,
    pub plan_id: String,
    pub created_at: DateTime<Utc>,
    pub last_login_at: Option<DateTime<Utc>>,
}

fn user_from(row: &sqlx::postgres::PgRow) -> User {
    User {
        id: row.get("id"),
        email_hash: row.get("email_hash"),
        email_encrypted: row.get("email_encrypted"),
        opaque_registration: row.get("opaque_registration"),
        email_verified: row.get("email_verified"),
        status: row.get("status"),
        plan_id: row.get("plan_id"),
        created_at: row.get("created_at"),
        last_login_at: row.get("last_login_at"),
    }
}

/// Создаёт пользователя. `None`, если почта уже занята.
pub async fn create_user(
    pool: &PgPool,
    id: Uuid,
    email_hash: &[u8],
    email_encrypted: &str,
    opaque_registration: &[u8],
    plan_id: &str,
) -> DbResult<Option<User>> {
    let row = sqlx::query(
        "INSERT INTO users (id, email_hash, email_encrypted, opaque_registration, plan_id)
         VALUES ($1, $2, $3, $4, $5)
         ON CONFLICT (email_hash) DO NOTHING
         RETURNING id, email_hash, email_encrypted, opaque_registration, email_verified, status, plan_id, created_at, last_login_at",
    )
        .bind(id)
        .bind(email_hash)
        .bind(email_encrypted)
        .bind(opaque_registration)
        .bind(plan_id)
        .fetch_optional(pool)
        .await?;
    Ok(row.as_ref().map(user_from))
}

pub async fn user_by_email_hash(pool: &PgPool, email_hash: &[u8]) -> DbResult<Option<User>> {
    let row = sqlx::query(
        "SELECT id, email_hash, email_encrypted, opaque_registration, email_verified, status, plan_id, created_at, last_login_at
         FROM users WHERE email_hash = $1",
    )
    .bind(email_hash)
    .fetch_optional(pool)
    .await?;
    Ok(row.as_ref().map(user_from))
}

pub async fn user_by_id(pool: &PgPool, id: Uuid) -> DbResult<Option<User>> {
    let row = sqlx::query(
        "SELECT id, email_hash, email_encrypted, opaque_registration, email_verified, status, plan_id, created_at, last_login_at
         FROM users WHERE id = $1",
    )
    .bind(id)
    .fetch_optional(pool)
    .await?;
    Ok(row.as_ref().map(user_from))
}

pub async fn touch_login(pool: &PgPool, id: Uuid) -> DbResult<()> {
    sqlx::query("UPDATE users SET last_login_at = now() WHERE id = $1")
        .bind(id)
        .execute(pool)
        .await?;
    Ok(())
}

pub async fn set_user_status(pool: &PgPool, id: Uuid, status: &str) -> DbResult<bool> {
    let done = sqlx::query("UPDATE users SET status = $2 WHERE id = $1")
        .bind(id)
        .bind(status)
        .execute(pool)
        .await?;
    Ok(done.rows_affected() > 0)
}

pub async fn set_user_plan(pool: &PgPool, id: Uuid, plan_id: &str) -> DbResult<bool> {
    let done = sqlx::query("UPDATE users SET plan_id = $2 WHERE id = $1")
        .bind(id)
        .bind(plan_id)
        .execute(pool)
        .await?;
    Ok(done.rows_affected() > 0)
}

/// Удаляет аккаунт со всеми данными и возвращает ключи объектов, которые
/// нужно удалить из хранилища.
pub async fn delete_user(pool: &PgPool, id: Uuid) -> DbResult<Option<Vec<String>>> {
    let mut tx = pool.begin().await?;
    let keys: Vec<String> =
        sqlx::query("SELECT r.object_key FROM revisions r JOIN vaults v ON v.id = r.vault_id WHERE v.user_id = $1")
            .bind(id)
            .fetch_all(&mut *tx)
            .await?
            .into_iter()
            .map(|row| row.get("object_key"))
            .collect();

    let done = sqlx::query("DELETE FROM users WHERE id = $1")
        .bind(id)
        .execute(&mut *tx)
        .await?;
    tx.commit().await?;
    Ok((done.rows_affected() > 0).then_some(keys))
}

// --- Коды подтверждения почты ---

pub async fn create_email_code(pool: &PgPool, user_id: Uuid, code_hash: &[u8], ttl: Duration) -> DbResult<()> {
    sqlx::query(
        "INSERT INTO email_codes (id, user_id, code_hash, expires_at) VALUES ($1, $2, $3, now() + make_interval(secs => $4))
         ON CONFLICT (user_id) DO UPDATE SET id=excluded.id, code_hash=excluded.code_hash,
            expires_at=excluded.expires_at, created_at=now(), attempts=0",
    )
    .bind(Uuid::new_v4())
    .bind(user_id)
    .bind(code_hash)
    .bind(ttl.as_secs() as i64)
    .execute(pool)
    .await?;
    Ok(())
}

/// Проверяет код и сразу помечает почту подтверждённой.
pub async fn consume_email_code(pool: &PgPool, user_id: Uuid, code_hash: &[u8]) -> DbResult<bool> {
    let mut tx = pool.begin().await?;
    // UPDATE блокирует строку до завершения транзакции, включая параллельные проверки.
    let attempt = sqlx::query(
        "UPDATE email_codes SET attempts = attempts + 1
        WHERE user_id = $1 AND expires_at > now() AND attempts < 5",
    )
    .bind(user_id)
    .execute(&mut *tx)
    .await?;
    if attempt.rows_affected() == 0 {
        return Ok(false);
    }
    let deleted = sqlx::query("DELETE FROM email_codes WHERE user_id = $1 AND code_hash = $2 AND expires_at > now()")
        .bind(user_id)
        .bind(code_hash)
        .execute(&mut *tx)
        .await?;
    if deleted.rows_affected() > 0 {
        sqlx::query("UPDATE users SET email_verified = TRUE WHERE id = $1")
            .bind(user_id)
            .execute(&mut *tx)
            .await?;
    }
    tx.commit().await?;
    Ok(deleted.rows_affected() > 0)
}

// --- Устройства и токены ---

#[derive(Debug, Clone)]
pub struct Device {
    pub id: Uuid,
    pub user_id: Uuid,
    pub name_encrypted: String,
    pub platform: String,
    pub created_at: DateTime<Utc>,
    pub last_seen_at: DateTime<Utc>,
    pub revoked_at: Option<DateTime<Utc>>,
}

fn device_from(row: &sqlx::postgres::PgRow) -> Device {
    Device {
        id: row.get("id"),
        user_id: row.get("user_id"),
        name_encrypted: row.get("name_encrypted"),
        platform: row.get("platform"),
        created_at: row.get("created_at"),
        last_seen_at: row.get("last_seen_at"),
        revoked_at: row.get("revoked_at"),
    }
}

pub async fn create_device(
    pool: &PgPool,
    id: Uuid,
    user_id: Uuid,
    token_hash: &[u8],
    name_encrypted: &str,
    platform: &str,
) -> DbResult<()> {
    sqlx::query("INSERT INTO devices (id, user_id, token_hash, name_encrypted, platform) VALUES ($1, $2, $3, $4, $5)")
        .bind(id)
        .bind(user_id)
        .bind(token_hash)
        .bind(name_encrypted)
        .bind(platform)
        .execute(pool)
        .await?;
    Ok(())
}

/// Действующее устройство по хешу долгоживущего токена.
pub async fn device_by_token_hash(pool: &PgPool, token_hash: &[u8]) -> DbResult<Option<Device>> {
    let row = sqlx::query(
        "SELECT id, user_id, name_encrypted, platform, created_at, last_seen_at, revoked_at
         FROM devices WHERE token_hash = $1 AND revoked_at IS NULL",
    )
    .bind(token_hash)
    .fetch_optional(pool)
    .await?;
    Ok(row.as_ref().map(device_from))
}

pub async fn list_devices(pool: &PgPool, user_id: Uuid) -> DbResult<Vec<Device>> {
    Ok(sqlx::query(
        "SELECT id, user_id, name_encrypted, platform, created_at, last_seen_at, revoked_at
         FROM devices WHERE user_id = $1 ORDER BY created_at",
    )
    .bind(user_id)
    .fetch_all(pool)
    .await?
    .iter()
    .map(device_from)
    .collect())
}

pub async fn count_active_devices(pool: &PgPool, user_id: Uuid) -> DbResult<i64> {
    let row = sqlx::query("SELECT count(*) AS n FROM devices WHERE user_id = $1 AND revoked_at IS NULL")
        .bind(user_id)
        .fetch_one(pool)
        .await?;
    Ok(row.get("n"))
}

pub async fn rename_device(pool: &PgPool, user_id: Uuid, device_id: Uuid, name_encrypted: &str) -> DbResult<bool> {
    let done = sqlx::query("UPDATE devices SET name_encrypted = $3 WHERE id = $1 AND user_id = $2")
        .bind(device_id)
        .bind(user_id)
        .bind(name_encrypted)
        .execute(pool)
        .await?;
    Ok(done.rows_affected() > 0)
}

pub async fn revoke_device(pool: &PgPool, user_id: Uuid, device_id: Uuid) -> DbResult<bool> {
    let done =
        sqlx::query("UPDATE devices SET revoked_at = now() WHERE id = $1 AND user_id = $2 AND revoked_at IS NULL")
            .bind(device_id)
            .bind(user_id)
            .execute(pool)
            .await?;
    Ok(done.rows_affected() > 0)
}

/// Отзывает все устройства пользователя, кроме указанного.
pub async fn revoke_other_devices(pool: &PgPool, user_id: Uuid, keep: Uuid) -> DbResult<u64> {
    let done =
        sqlx::query("UPDATE devices SET revoked_at = now() WHERE user_id = $1 AND id <> $2 AND revoked_at IS NULL")
            .bind(user_id)
            .bind(keep)
            .execute(pool)
            .await?;
    Ok(done.rows_affected())
}

pub async fn touch_device(pool: &PgPool, device_id: Uuid) -> DbResult<()> {
    sqlx::query("UPDATE devices SET last_seen_at = now() WHERE id = $1")
        .bind(device_id)
        .execute(pool)
        .await?;
    Ok(())
}

pub async fn create_access_token(pool: &PgPool, token_hash: &[u8], device_id: Uuid, ttl: Duration) -> DbResult<()> {
    sqlx::query("INSERT INTO access_tokens (token_hash, device_id, expires_at) VALUES ($1, $2, now() + make_interval(secs => $3))")
        .bind(token_hash)
        .bind(device_id)
        .bind(ttl.as_secs() as i64)
        .execute(pool)
        .await?;
    Ok(())
}

#[derive(Debug, Clone)]
pub struct AuthRow {
    pub user_id: Uuid,
    pub device_id: Uuid,
    pub status: String,
    pub plan_id: String,
    pub email_verified: bool,
}

/// Действующий токен доступа: устройство не отозвано, токен не истёк.
pub async fn auth_by_access_token(pool: &PgPool, token_hash: &[u8]) -> DbResult<Option<AuthRow>> {
    let row = sqlx::query(
        "SELECT u.id AS user_id, d.id AS device_id, u.status, u.plan_id, u.email_verified
         FROM access_tokens t
         JOIN devices d ON d.id = t.device_id AND d.revoked_at IS NULL
         JOIN users u ON u.id = d.user_id
         WHERE t.token_hash = $1 AND t.expires_at > now()",
    )
    .bind(token_hash)
    .fetch_optional(pool)
    .await?;

    Ok(row.map(|row| AuthRow {
        user_id: row.get("user_id"),
        device_id: row.get("device_id"),
        status: row.get("status"),
        plan_id: row.get("plan_id"),
        email_verified: row.get("email_verified"),
    }))
}

pub async fn delete_expired_tokens(pool: &PgPool) -> DbResult<()> {
    sqlx::query("DELETE FROM access_tokens WHERE expires_at < now()")
        .execute(pool)
        .await?;
    sqlx::query("DELETE FROM web_sessions WHERE expires_at < now()")
        .execute(pool)
        .await?;
    sqlx::query("DELETE FROM web_security_challenges WHERE expires_at < now()")
        .execute(pool)
        .await?;
    sqlx::query("DELETE FROM login_sessions WHERE expires_at < now()")
        .execute(pool)
        .await?;
    Ok(())
}

// --- Сессии входа ---

pub async fn create_login_session(
    pool: &PgPool,
    id: Uuid,
    user_id: Option<Uuid>,
    state: &[u8],
    ttl: Duration,
) -> DbResult<()> {
    sqlx::query("INSERT INTO login_sessions (id, user_id, state, expires_at) VALUES ($1, $2, $3, now() + make_interval(secs => $4))")
        .bind(id)
        .bind(user_id)
        .bind(state)
        .bind(ttl.as_secs() as i64)
        .execute(pool)
        .await?;
    Ok(())
}

/// Забирает сессию входа: второй раз использовать её нельзя.
pub async fn take_login_session(pool: &PgPool, id: Uuid) -> DbResult<Option<(Option<Uuid>, Vec<u8>)>> {
    let row = sqlx::query("DELETE FROM login_sessions WHERE id = $1 AND expires_at > now() RETURNING user_id, state")
        .bind(id)
        .fetch_optional(pool)
        .await?;
    Ok(row.map(|row| (row.get("user_id"), row.get("state"))))
}

// --- Базы ---

#[derive(Debug, Clone, sqlx::FromRow)]
pub struct VaultRow {
    pub id: Uuid,
    pub name: String,
    pub current_revision: i64,
    pub size: i64,
    pub sha256: String,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

#[derive(Debug, Clone, sqlx::FromRow)]
pub struct RevisionRow {
    pub vault_id: Uuid,
    pub revision: i64,
    pub object_key: String,
    pub sha256: String,
    pub size: i64,
    pub device_id: String,
    pub restored_from: Option<i64>,
    pub created_at: DateTime<Utc>,
}

/// Результат попытки добавить ревизию.
#[derive(Debug)]
pub enum Append {
    Created(VaultRow),
    /// Текущая ревизия сервера не совпала с ожидаемой клиентом.
    Conflict {
        current_revision: i64,
    },
    Missing,
}

#[allow(clippy::too_many_arguments)]
pub async fn create_vault(
    pool: &PgPool,
    id: Uuid,
    user_id: Uuid,
    name: &str,
    object_key: &str,
    sha256: &str,
    size: i64,
    device_id: &str,
) -> DbResult<VaultRow> {
    let mut tx = pool.begin().await?;

    sqlx::query(
        "INSERT INTO vaults (id, user_id, name, current_revision, size, sha256) VALUES ($1, $2, $3, 1, $4, $5)",
    )
    .bind(id)
    .bind(user_id)
    .bind(name)
    .bind(size)
    .bind(sha256)
    .execute(&mut *tx)
    .await?;

    sqlx::query(
        "INSERT INTO revisions (vault_id, revision, object_key, sha256, size, device_id)
         VALUES ($1, 1, $2, $3, $4, $5)",
    )
    .bind(id)
    .bind(object_key)
    .bind(sha256)
    .bind(size)
    .bind(device_id)
    .execute(&mut *tx)
    .await?;

    let vault = sqlx::query_as::<_, VaultRow>("SELECT * FROM vaults WHERE id = $1")
        .bind(id)
        .fetch_one(&mut *tx)
        .await?;

    tx.commit().await?;
    Ok(vault)
}

pub async fn list_vaults(pool: &PgPool, user_id: Uuid) -> DbResult<Vec<VaultRow>> {
    sqlx::query_as::<_, VaultRow>("SELECT * FROM vaults WHERE user_id = $1 ORDER BY created_at")
        .bind(user_id)
        .fetch_all(pool)
        .await
}

pub async fn get_vault(pool: &PgPool, user_id: Uuid, id: Uuid) -> DbResult<Option<VaultRow>> {
    sqlx::query_as::<_, VaultRow>("SELECT * FROM vaults WHERE id = $1 AND user_id = $2")
        .bind(id)
        .bind(user_id)
        .fetch_optional(pool)
        .await
}

pub async fn count_vaults(pool: &PgPool, user_id: Uuid) -> DbResult<i64> {
    let row = sqlx::query("SELECT count(*) AS n FROM vaults WHERE user_id = $1")
        .bind(user_id)
        .fetch_one(pool)
        .await?;
    Ok(row.get("n"))
}

pub async fn list_revisions(pool: &PgPool, user_id: Uuid, vault_id: Uuid) -> DbResult<Vec<RevisionRow>> {
    sqlx::query_as::<_, RevisionRow>(
        "SELECT r.* FROM revisions r JOIN vaults v ON v.id = r.vault_id
         WHERE r.vault_id = $1 AND v.user_id = $2 ORDER BY r.revision DESC",
    )
    .bind(vault_id)
    .bind(user_id)
    .fetch_all(pool)
    .await
}

pub async fn get_revision(
    pool: &PgPool,
    user_id: Uuid,
    vault_id: Uuid,
    revision: i64,
) -> DbResult<Option<RevisionRow>> {
    sqlx::query_as::<_, RevisionRow>(
        "SELECT r.* FROM revisions r JOIN vaults v ON v.id = r.vault_id
         WHERE r.vault_id = $1 AND r.revision = $2 AND v.user_id = $3",
    )
    .bind(vault_id)
    .bind(revision)
    .bind(user_id)
    .fetch_optional(pool)
    .await
}

/// Добавляет ревизию. Если `if_match` задан и не совпадает с текущей ревизией,
/// изменение отклоняется: проверка и запись выполняются в одной транзакции
/// с блокировкой строки базы.
#[allow(clippy::too_many_arguments)]
pub async fn append_revision(
    pool: &PgPool,
    user_id: Uuid,
    id: Uuid,
    if_match: Option<i64>,
    object_key: &str,
    sha256: &str,
    size: i64,
    device_id: &str,
    restored_from: Option<i64>,
) -> DbResult<Append> {
    let mut tx = pool.begin().await?;

    let Some(row) = sqlx::query("SELECT current_revision FROM vaults WHERE id = $1 AND user_id = $2 FOR UPDATE")
        .bind(id)
        .bind(user_id)
        .fetch_optional(&mut *tx)
        .await?
    else {
        return Ok(Append::Missing);
    };
    let current: i64 = row.get("current_revision");

    if let Some(expected) = if_match
        && expected != current
    {
        return Ok(Append::Conflict {
            current_revision: current,
        });
    }

    let next = current + 1;
    sqlx::query(
        "INSERT INTO revisions (vault_id, revision, object_key, sha256, size, device_id, restored_from)
         VALUES ($1, $2, $3, $4, $5, $6, $7)",
    )
    .bind(id)
    .bind(next)
    .bind(object_key)
    .bind(sha256)
    .bind(size)
    .bind(device_id)
    .bind(restored_from)
    .execute(&mut *tx)
    .await?;

    sqlx::query("UPDATE vaults SET current_revision = $2, sha256 = $3, size = $4, updated_at = now() WHERE id = $1")
        .bind(id)
        .bind(next)
        .bind(sha256)
        .bind(size)
        .execute(&mut *tx)
        .await?;

    let vault = sqlx::query_as::<_, VaultRow>("SELECT * FROM vaults WHERE id = $1")
        .bind(id)
        .fetch_one(&mut *tx)
        .await?;

    tx.commit().await?;
    Ok(Append::Created(vault))
}

/// Удаляет базу и возвращает ключи её объектов, которые нужно удалить из хранилища.
pub async fn delete_vault(pool: &PgPool, user_id: Uuid, id: Uuid) -> DbResult<Option<Vec<String>>> {
    let mut tx = pool.begin().await?;

    let keys: Vec<String> = sqlx::query(
        "SELECT r.object_key FROM revisions r JOIN vaults v ON v.id = r.vault_id WHERE r.vault_id = $1 AND v.user_id = $2",
    )
    .bind(id)
    .bind(user_id)
    .fetch_all(&mut *tx)
    .await?
    .into_iter()
    .map(|row| row.get("object_key"))
    .collect();

    let deleted = sqlx::query("DELETE FROM vaults WHERE id = $1 AND user_id = $2")
        .bind(id)
        .bind(user_id)
        .execute(&mut *tx)
        .await?;

    tx.commit().await?;
    Ok((deleted.rows_affected() > 0).then_some(keys))
}

/// Ревизии, которые выходят за пределы квоты: всё, что старше `keep` последних,
/// и всё, что старше `retention_days` (кроме текущей ревизии). Ноль — без ограничения.
pub async fn expired_revisions(
    pool: &PgPool,
    vault_id: Uuid,
    keep: i64,
    retention_days: i64,
) -> DbResult<Vec<(i64, String)>> {
    let rows = sqlx::query(
        "SELECT revision, object_key FROM revisions
         WHERE vault_id = $1
           AND revision <> (SELECT current_revision FROM vaults WHERE id = $1)
           AND (
             ($2 > 0 AND revision <= (SELECT current_revision FROM vaults WHERE id = $1) - $2)
             OR ($3 > 0 AND created_at < now() - ($3 || ' days')::interval)
           )",
    )
    .bind(vault_id)
    .bind(keep)
    .bind(retention_days)
    .fetch_all(pool)
    .await?;
    Ok(rows
        .into_iter()
        .map(|row| (row.get("revision"), row.get("object_key")))
        .collect())
}

pub async fn delete_revisions(pool: &PgPool, vault_id: Uuid, revisions: &[i64]) -> DbResult<()> {
    if revisions.is_empty() {
        return Ok(());
    }
    sqlx::query("DELETE FROM revisions WHERE vault_id = $1 AND revision = ANY($2)")
        .bind(vault_id)
        .bind(revisions)
        .execute(pool)
        .await?;
    Ok(())
}

// --- Журнал и использование ---

pub async fn audit(
    pool: &PgPool,
    user_id: Option<Uuid>,
    device_id: Option<Uuid>,
    action: &str,
    details: serde_json::Value,
) -> DbResult<()> {
    sqlx::query("INSERT INTO audit_log (user_id, device_id, action, details) VALUES ($1, $2, $3, $4)")
        .bind(user_id)
        .bind(device_id)
        .bind(action)
        .bind(details)
        .execute(pool)
        .await?;
    Ok(())
}

pub async fn add_usage(
    pool: &PgPool,
    user_id: Uuid,
    uploads: i64,
    downloads: i64,
    bytes_in: i64,
    bytes_out: i64,
) -> DbResult<()> {
    sqlx::query(
        "INSERT INTO usage_daily (day, user_id, uploads, downloads, bytes_in, bytes_out)
         VALUES (CURRENT_DATE, $1, $2, $3, $4, $5)
         ON CONFLICT (day, user_id) DO UPDATE SET
           uploads = usage_daily.uploads + EXCLUDED.uploads,
           downloads = usage_daily.downloads + EXCLUDED.downloads,
           bytes_in = usage_daily.bytes_in + EXCLUDED.bytes_in,
           bytes_out = usage_daily.bytes_out + EXCLUDED.bytes_out",
    )
    .bind(user_id)
    .bind(uploads)
    .bind(downloads)
    .bind(bytes_in)
    .bind(bytes_out)
    .execute(pool)
    .await?;
    Ok(())
}

// --- Планы ---

#[derive(Debug, Clone)]
pub struct Plan {
    pub id: String,
    pub name: String,
    pub quotas: Quotas,
    pub sort_order: i32,
}

fn plan_from(row: &sqlx::postgres::PgRow) -> Plan {
    Plan {
        id: row.get("id"),
        name: row.get("name"),
        quotas: serde_json::from_value(row.get("quotas")).unwrap_or_default(),
        sort_order: row.get("sort_order"),
    }
}

pub async fn list_plans(pool: &PgPool) -> DbResult<Vec<Plan>> {
    Ok(
        sqlx::query("SELECT id, name, quotas, sort_order FROM plans ORDER BY sort_order, id")
            .fetch_all(pool)
            .await?
            .iter()
            .map(plan_from)
            .collect(),
    )
}

pub async fn plan_quotas(pool: &PgPool, plan_id: &str) -> DbResult<Option<Quotas>> {
    let row = sqlx::query("SELECT quotas FROM plans WHERE id = $1")
        .bind(plan_id)
        .fetch_optional(pool)
        .await?;
    Ok(row.map(|row| serde_json::from_value(row.get("quotas")).unwrap_or_default()))
}

pub async fn update_plan(pool: &PgPool, id: &str, name: &str, quotas: Quotas) -> DbResult<bool> {
    let done = sqlx::query("UPDATE plans SET name = $2, quotas = $3 WHERE id = $1")
        .bind(id)
        .bind(name)
        .bind(serde_json::to_value(quotas).unwrap_or_default())
        .execute(pool)
        .await?;
    Ok(done.rows_affected() > 0)
}

// --- Администраторы ---

#[derive(Debug, Clone)]
pub struct Admin {
    pub id: Uuid,
    pub email: String,
    pub role: String,
    pub passkey: Option<serde_json::Value>,
    pub created_at: DateTime<Utc>,
    pub last_login_at: Option<DateTime<Utc>>,
}

fn admin_from(row: &sqlx::postgres::PgRow) -> Admin {
    Admin {
        id: row.get("id"),
        email: row.get("email"),
        role: row.get("role"),
        passkey: row.get("passkey"),
        created_at: row.get("created_at"),
        last_login_at: row.get("last_login_at"),
    }
}

/// Создаёт администратора без passkey и выдаёт одноразовый токен регистрации.
/// `false`, если такой адрес уже есть.
pub async fn create_admin(pool: &PgPool, email: &str, role: &str, token_hash: &[u8], ttl: Duration) -> DbResult<bool> {
    let done = sqlx::query(
        "INSERT INTO admin_users (id, email, role, registration_token_hash, registration_expires_at)
         VALUES ($1, $2, $3, $4, now() + make_interval(secs => $5))
         ON CONFLICT (email) DO NOTHING",
    )
    .bind(Uuid::new_v4())
    .bind(email)
    .bind(role)
    .bind(token_hash)
    .bind(ttl.as_secs() as i64)
    .execute(pool)
    .await?;
    Ok(done.rows_affected() > 0)
}

pub async fn list_admins(pool: &PgPool) -> DbResult<Vec<Admin>> {
    Ok(
        sqlx::query("SELECT id, email, role, passkey, created_at, last_login_at FROM admin_users ORDER BY created_at")
            .fetch_all(pool)
            .await?
            .iter()
            .map(admin_from)
            .collect(),
    )
}

pub async fn admin_by_email(pool: &PgPool, email: &str) -> DbResult<Option<Admin>> {
    Ok(
        sqlx::query("SELECT id, email, role, passkey, created_at, last_login_at FROM admin_users WHERE email = $1")
            .bind(email)
            .fetch_optional(pool)
            .await?
            .as_ref()
            .map(admin_from),
    )
}

/// Администратор с действующим токеном первичной регистрации.
pub async fn admin_by_registration_token(pool: &PgPool, token_hash: &[u8]) -> DbResult<Option<Admin>> {
    Ok(sqlx::query(
        "SELECT id, email, role, passkey, created_at, last_login_at FROM admin_users
         WHERE registration_token_hash = $1 AND registration_expires_at > now() AND passkey IS NULL",
    )
    .bind(token_hash)
    .fetch_optional(pool)
    .await?
    .as_ref()
    .map(admin_from))
}

/// Сохраняет passkey и удаляет одноразовый токен регистрации.
pub async fn set_admin_passkey(pool: &PgPool, id: Uuid, passkey: serde_json::Value) -> DbResult<()> {
    sqlx::query(
        "UPDATE admin_users SET passkey = $2, registration_token_hash = NULL, registration_expires_at = NULL WHERE id = $1",
    )
    .bind(id)
    .bind(passkey)
    .execute(pool)
    .await?;
    Ok(())
}

pub async fn touch_admin_login(pool: &PgPool, id: Uuid) -> DbResult<()> {
    sqlx::query("UPDATE admin_users SET last_login_at = now() WHERE id = $1")
        .bind(id)
        .execute(pool)
        .await?;
    Ok(())
}

pub async fn create_admin_session(pool: &PgPool, token_hash: &[u8], admin_id: Uuid, ttl: Duration) -> DbResult<()> {
    sqlx::query("INSERT INTO admin_sessions (token_hash, admin_id, expires_at) VALUES ($1, $2, now() + make_interval(secs => $3))")
        .bind(token_hash)
        .bind(admin_id)
        .bind(ttl.as_secs() as i64)
        .execute(pool)
        .await?;
    Ok(())
}

pub async fn admin_by_session(pool: &PgPool, token_hash: &[u8]) -> DbResult<Option<Admin>> {
    Ok(sqlx::query(
        "SELECT a.id, a.email, a.role, a.passkey, a.created_at, a.last_login_at
         FROM admin_sessions s JOIN admin_users a ON a.id = s.admin_id
         WHERE s.token_hash = $1 AND s.expires_at > now()",
    )
    .bind(token_hash)
    .fetch_optional(pool)
    .await?
    .as_ref()
    .map(admin_from))
}

pub async fn delete_admin_session(pool: &PgPool, token_hash: &[u8]) -> DbResult<()> {
    sqlx::query("DELETE FROM admin_sessions WHERE token_hash = $1")
        .bind(token_hash)
        .execute(pool)
        .await?;
    Ok(())
}

pub async fn admin_audit(
    pool: &PgPool,
    admin_id: Option<Uuid>,
    action: &str,
    params: serde_json::Value,
) -> DbResult<()> {
    sqlx::query("INSERT INTO admin_audit_log (admin_id, action, params) VALUES ($1, $2, $3)")
        .bind(admin_id)
        .bind(action)
        .bind(params)
        .execute(pool)
        .await?;
    Ok(())
}
