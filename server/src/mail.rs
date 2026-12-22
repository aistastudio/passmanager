//! Доставка одноразовых кодов. Ни код, ни адрес не попадают в журнал.
use crate::error::{ApiError, ApiResult};
use lettre::{
    AsyncSmtpTransport, AsyncTransport, Message, Tokio1Executor, message::Mailbox,
    transport::smtp::authentication::Credentials,
};

pub enum Mailer {
    Disabled,
    Smtp {
        from: Mailbox,
        transport: Box<AsyncSmtpTransport<Tokio1Executor>>,
    },
    // Внедряется тестами без подключения к сети.
    Channel(std::sync::mpsc::Sender<(String, String)>),
}

impl Mailer {
    pub fn from_env() -> anyhow::Result<Self> {
        use std::env::var;
        let Ok(host) = var("SMTP_HOST") else {
            return Ok(Self::Disabled);
        };
        if host.trim().is_empty() {
            return Ok(Self::Disabled);
        }
        let from: Mailbox = var("SMTP_FROM")?.parse()?;
        let credentials = Credentials::new(var("SMTP_USERNAME")?, var("SMTP_PASSWORD")?);
        let transport = AsyncSmtpTransport::<Tokio1Executor>::relay(&host)?
            .port(var("SMTP_PORT").unwrap_or_else(|_| "465".into()).parse()?)
            .credentials(credentials)
            .build();
        Ok(Self::Smtp {
            from,
            transport: Box::new(transport),
        })
    }

    pub fn ensure_enabled(&self) -> ApiResult<()> {
        if matches!(self, Self::Disabled) {
            return Err(ApiError::BadRequest("Для подтверждения почты настройте SMTP".into()));
        }
        Ok(())
    }

    /// Шестизначный код подтверждения: равномерное число от 0 до 999999.
    pub fn generate_code() -> String {
        // Значения, не кратные 1 000 000, отбрасываются, чтобы не было смещения.
        let code = loop {
            let value: u32 = rand::random();
            if value < 4_000_000_000 {
                break value % 1_000_000;
            }
        };
        format!("{code:06}")
    }

    pub async fn send_verification(&self, email: &str, code: &str) -> ApiResult<()> {
        let failed = || ApiError::Internal("Не удалось отправить код подтверждения".into());
        match self {
            Self::Disabled => self.ensure_enabled(),
            Self::Channel(sender) => sender.send((email.into(), code.into())).map_err(|_| failed()),
            Self::Smtp { from, transport } => {
                let message = Message::builder()
                    .from(from.clone())
                    .to(email.parse().map_err(|_| failed())?)
                    .subject("Подтверждение почты Passmanager")
                    .body(format!(
                        "Ваш код Passmanager — {code}. Он действует 15 минут. Никому его не сообщайте."
                    ))
                    .map_err(|_| failed())?;
                transport.send(message).await.map_err(|_| failed())?;
                Ok(())
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn disabled_delivery_cannot_be_enabled_by_settings_alone() {
        assert!(Mailer::Disabled.ensure_enabled().is_err());
    }

    #[test]
    fn code_is_six_digits() {
        for _ in 0..100 {
            let code = Mailer::generate_code();
            assert_eq!(code.len(), 6, "{code}");
            assert!(code.chars().all(|c| c.is_ascii_digit()), "{code}");
        }
    }
}
