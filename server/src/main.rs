use std::time::Duration;

use anyhow::{Context, Result, bail};
use passmanager_sync_protocol::{email, tokens};
use passmanager_sync_server::{AppState, config::Config, db, serve, serve_admin};
use sqlx::PgPool;
use tracing_subscriber::EnvFilter;

const REGISTRATION_TTL: Duration = Duration::from_secs(24 * 60 * 60);
const USAGE: &str = "Использование:\n  passmanager-sync-server [serve]\n  passmanager-sync-server admin add <почта> [--role viewer|operator|admin]\n  passmanager-sync-server admin list";

#[tokio::main]
async fn main() -> Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("info")))
        .init();

    let args: Vec<String> = std::env::args().skip(1).collect();
    let config = Config::from_env()?;
    let pool = db::connect(&config.database_url)
        .await
        .context("Не удалось подключиться к Postgres")?;
    db::migrate(&pool).await.context("Не удалось применить миграции")?;

    match args.first().map(String::as_str) {
        None | Some("serve") => run_server(pool, config).await,
        Some("admin") => admin_command(&pool, &args[1..]).await,
        Some(other) => bail!("Неизвестная команда: {other}\n\n{USAGE}"),
    }
}

async fn run_server(pool: PgPool, config: Config) -> Result<()> {
    let blobs = config.blob_store()?;
    let bind = config.bind;
    let admin_bind = config.admin_bind;
    let mut state = AppState::new(pool, blobs, config).await?;
    state.mailer = std::sync::Arc::new(passmanager_sync_server::mail::Mailer::from_env()?);
    if passmanager_sync_server::settings::Settings::load(&state.pool)
        .await?
        .email_verification
    {
        state.mailer.ensure_enabled()?;
    }

    // Истёкшие токены и сессии входа удаляются в фоне.
    let cleanup_pool = state.pool.clone();
    tokio::spawn(async move {
        loop {
            tokio::time::sleep(Duration::from_secs(10 * 60)).await;
            if let Err(error) = db::delete_expired_tokens(&cleanup_pool).await {
                tracing::warn!(%error, "не удалось удалить истёкшие токены");
            }
        }
    });

    let listener = tokio::net::TcpListener::bind(bind)
        .await
        .with_context(|| format!("Не удалось занять адрес {bind}"))?;
    tracing::info!(addr = %bind, "сервер синхронизации запущен");

    match admin_bind {
        Some(admin_bind) => {
            let admin_listener = tokio::net::TcpListener::bind(admin_bind)
                .await
                .with_context(|| format!("Не удалось занять адрес {admin_bind}"))?;
            tracing::info!(addr = %admin_bind, "админ-панель запущена на отдельном адресе");
            let admin_state = state.clone();
            tokio::spawn(async move {
                if let Err(error) = serve_admin(admin_state, admin_listener).await {
                    tracing::error!(%error, "админ-панель остановлена");
                }
            });
            serve(state, listener).await
        }
        None => {
            tracing::info!("админ-панель доступна по пути /admin");
            serve(state, listener).await
        }
    }
}

/// Команды администратора: выдача токена для регистрации passkey и список.
async fn admin_command(pool: &PgPool, args: &[String]) -> Result<()> {
    match args.first().map(String::as_str) {
        Some("add") => {
            let address = args
                .get(1)
                .ok_or_else(|| anyhow::anyhow!("Укажите почту администратора\n\n{USAGE}"))?;
            let role = args
                .iter()
                .position(|arg| arg == "--role")
                .and_then(|index| args.get(index + 1))
                .map(String::as_str)
                .unwrap_or("admin");
            if !matches!(role, "viewer" | "operator" | "admin") {
                bail!("Роль должна быть viewer, operator или admin");
            }

            let address = email::normalize(address).map_err(|e| anyhow::anyhow!("{e}"))?;
            let token = tokens::generate_token();
            let created = db::create_admin(pool, &address, role, &tokens::hash_token(&token), REGISTRATION_TTL)
                .await
                .context("Не удалось создать администратора")?;
            if !created {
                bail!("Администратор с такой почтой уже есть");
            }

            println!("Администратор {address} создан, роль: {role}.");
            println!("Токен регистрации passkey (действует 24 часа):");
            println!("{token}");
            println!("Откройте админ-панель и введите токен на странице регистрации.");
            Ok(())
        }
        Some("list") => {
            let admins = db::list_admins(pool).await.context("Не удалось получить список")?;
            if admins.is_empty() {
                println!("Администраторов пока нет.");
            }
            for admin in admins {
                let passkey = if admin.passkey.is_some() {
                    "passkey"
                } else {
                    "не зарегистрирован"
                };
                println!("{}\t{}\t{}", admin.email, admin.role, passkey);
            }
            Ok(())
        }
        _ => bail!("{USAGE}"),
    }
}
