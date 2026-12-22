//! Настройки сервера, которые администратор меняет без перезапуска.
//!
//! Хранятся одной строкой JSON в `server_config` и читаются при каждом запросе
//! (дешёвый запрос к Postgres), чтобы изменения применялись сразу.

use serde::{Deserialize, Serialize};
use sqlx::{PgPool, Row};

use crate::error::{ApiError, ApiResult};

/// Квоты тарифа. Ноль означает «без ограничения».
#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Quotas {
    pub max_devices: i64,
    pub max_vaults: i64,
    pub max_vault_bytes: i64,
    pub max_revisions: i64,
    pub retention_days: i64,
}

impl Quotas {
    pub fn allows(&self, limit: i64, used: i64) -> bool {
        limit <= 0 || used < limit
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum RegistrationMode {
    #[default]
    Open,
    Invite,
    Closed,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Features {
    /// Вход в аккаунт по passkey (этап 2).
    pub passkey_login: bool,
    pub web_ui: bool,
    pub mobile_sync: bool,
    pub two_factor: bool,
}

impl Default for Features {
    fn default() -> Self {
        Self {
            passkey_login: false,
            web_ui: true,
            mobile_sync: false,
            two_factor: false,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct RateLimits {
    pub auth_per_minute: u32,
    pub upload_per_minute: u32,
}

impl Default for RateLimits {
    fn default() -> Self {
        Self {
            auth_per_minute: 20,
            upload_per_minute: 60,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Settings {
    pub registration: RegistrationMode,
    pub email_verification: bool,
    /// Общий выключатель тарифов: при выключенных тарифах все получают `default_plan`.
    pub plans_enabled: bool,
    pub default_plan: String,
    pub maintenance: bool,
    pub features: Features,
    pub rate_limits: RateLimits,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            registration: RegistrationMode::Open,
            email_verification: false,
            plans_enabled: false,
            default_plan: "unlimited".to_string(),
            maintenance: false,
            features: Features::default(),
            rate_limits: RateLimits::default(),
        }
    }
}

const KEY: &str = "settings";

impl Settings {
    pub fn validate(&self) -> ApiResult<()> {
        let limits = self.rate_limits;
        if limits.auth_per_minute == 0 || limits.auth_per_minute > 10_000 {
            return Err(ApiError::BadRequest(
                "Лимит входа должен быть от 1 до 10000 в минуту".into(),
            ));
        }
        if limits.upload_per_minute == 0 || limits.upload_per_minute > 100_000 {
            return Err(ApiError::BadRequest(
                "Лимит загрузок должен быть от 1 до 100000 в минуту".into(),
            ));
        }
        if !self
            .default_plan
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
        {
            return Err(ApiError::BadRequest(
                "Некорректный идентификатор плана по умолчанию".into(),
            ));
        }
        Ok(())
    }

    pub async fn load(pool: &PgPool) -> ApiResult<Self> {
        let row = sqlx::query("SELECT value FROM server_config WHERE key = $1")
            .bind(KEY)
            .fetch_optional(pool)
            .await
            .map_err(ApiError::internal)?;
        match row {
            Some(row) => serde_json::from_value(row.get("value"))
                .map_err(|e| ApiError::internal(format!("настройки сервера повреждены: {e}"))),
            None => Ok(Self::default()),
        }
    }

    pub async fn save(&self, pool: &PgPool) -> ApiResult<()> {
        let value = serde_json::to_value(self).map_err(ApiError::internal)?;
        sqlx::query(
            "INSERT INTO server_config (key, value, updated_at) VALUES ($1, $2, now())
             ON CONFLICT (key) DO UPDATE SET value = EXCLUDED.value, updated_at = now()",
        )
        .bind(KEY)
        .bind(value)
        .execute(pool)
        .await
        .map_err(ApiError::internal)?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_are_valid_and_survive_serialization() {
        let settings = Settings::default();
        settings.validate().expect("значения по умолчанию корректны");

        let json = serde_json::to_string(&settings).expect("сериализация");
        let restored: Settings = serde_json::from_str(&json).expect("десериализация");
        assert_eq!(settings, restored);
    }

    #[test]
    fn invalid_limits_are_rejected() {
        let mut settings = Settings::default();
        settings.rate_limits.auth_per_minute = 0;
        assert!(settings.validate().is_err());

        let settings = Settings {
            default_plan: "план с пробелами".into(),
            ..Settings::default()
        };
        assert!(settings.validate().is_err());
    }

    #[test]
    fn zero_quota_means_unlimited() {
        let quotas = Quotas::default();
        assert!(quotas.allows(quotas.max_devices, 1_000_000));
        let limited = Quotas {
            max_devices: 2,
            ..Quotas::default()
        };
        assert!(limited.allows(2, 1));
        assert!(!limited.allows(2, 2));
    }
}
