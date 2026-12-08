//! Слой метаданных: Postgres. Блобы здесь не хранятся — только ключи объектов.

use chrono::{DateTime, Utc};
use sqlx::postgres::PgPoolOptions;
use sqlx::{PgPool, Row};
use uuid::Uuid;

pub type DbResult<T> = Result<T, sqlx::Error>;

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
    Conflict { current_revision: i64 },
    Missing,
}

pub async fn connect(database_url: &str) -> DbResult<PgPool> {
    PgPoolOptions::new()
        .max_connections(10)
        .acquire_timeout(std::time::Duration::from_secs(10))
        .connect(database_url)
        .await
}

pub async fn migrate(pool: &PgPool) -> Result<(), sqlx::migrate::MigrateError> {
    sqlx::migrate!("./migrations").run(pool).await
}

pub async fn create_vault(
    pool: &PgPool,
    id: Uuid,
    name: &str,
    object_key: &str,
    sha256: &str,
    size: i64,
    device_id: &str,
) -> DbResult<VaultRow> {
    let mut tx = pool.begin().await?;

    sqlx::query(
        "INSERT INTO vaults (id, name, current_revision, size, sha256) VALUES ($1, $2, 1, $3, $4)",
    )
    .bind(id)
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

pub async fn list_vaults(pool: &PgPool) -> DbResult<Vec<VaultRow>> {
    sqlx::query_as::<_, VaultRow>("SELECT * FROM vaults ORDER BY created_at")
        .fetch_all(pool)
        .await
}

pub async fn get_vault(pool: &PgPool, id: Uuid) -> DbResult<Option<VaultRow>> {
    sqlx::query_as::<_, VaultRow>("SELECT * FROM vaults WHERE id = $1")
        .bind(id)
        .fetch_optional(pool)
        .await
}

pub async fn list_revisions(pool: &PgPool, id: Uuid) -> DbResult<Vec<RevisionRow>> {
    sqlx::query_as::<_, RevisionRow>(
        "SELECT * FROM revisions WHERE vault_id = $1 ORDER BY revision DESC",
    )
    .bind(id)
    .fetch_all(pool)
    .await
}

pub async fn get_revision(pool: &PgPool, id: Uuid, revision: i64) -> DbResult<Option<RevisionRow>> {
    sqlx::query_as::<_, RevisionRow>(
        "SELECT * FROM revisions WHERE vault_id = $1 AND revision = $2",
    )
    .bind(id)
    .bind(revision)
    .fetch_optional(pool)
    .await
}

/// Добавляет ревизию. Если `if_match` задан и не совпадает с текущей ревизией,
/// изменение отклоняется: проверка и запись выполняются в одной транзакции
/// с блокировкой строки базы.
#[allow(clippy::too_many_arguments)]
pub async fn append_revision(
    pool: &PgPool,
    id: Uuid,
    if_match: Option<i64>,
    object_key: &str,
    sha256: &str,
    size: i64,
    device_id: &str,
    restored_from: Option<i64>,
) -> DbResult<Append> {
    let mut tx = pool.begin().await?;

    let Some(row) = sqlx::query("SELECT current_revision FROM vaults WHERE id = $1 FOR UPDATE")
        .bind(id)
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

    sqlx::query(
        "UPDATE vaults SET current_revision = $2, sha256 = $3, size = $4, updated_at = now() WHERE id = $1",
    )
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
pub async fn delete_vault(pool: &PgPool, id: Uuid) -> DbResult<Option<Vec<String>>> {
    let mut tx = pool.begin().await?;

    let keys: Vec<String> = sqlx::query("SELECT object_key FROM revisions WHERE vault_id = $1")
        .bind(id)
        .fetch_all(&mut *tx)
        .await?
        .into_iter()
        .map(|row| row.get("object_key"))
        .collect();

    let deleted = sqlx::query("DELETE FROM vaults WHERE id = $1")
        .bind(id)
        .execute(&mut *tx)
        .await?;

    tx.commit().await?;
    Ok((deleted.rows_affected() > 0).then_some(keys))
}
