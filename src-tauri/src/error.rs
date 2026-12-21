use serde::Serialize;

/// Ошибка, отдаваемая во фронтенд: машинный код + текст для показа пользователю.
#[derive(Debug, Clone, Serialize)]
pub struct AppError {
    pub code: &'static str,
    pub message: String,
}

pub type AppResult<T> = Result<T, AppError>;

impl AppError {
    pub fn new(code: &'static str, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
        }
    }

    pub fn not_found(what: &str) -> Self {
        Self::new("not_found", format!("Не найдено: {what}"))
    }

    pub fn locked() -> Self {
        Self::new("locked", "База заблокирована")
    }

    pub fn invalid(message: impl Into<String>) -> Self {
        Self::new("invalid_input", message)
    }

    pub fn internal(message: impl Into<String>) -> Self {
        Self::new("internal", message)
    }
}

impl From<std::io::Error> for AppError {
    fn from(e: std::io::Error) -> Self {
        Self::new("io", format!("Ошибка ввода-вывода: {e}"))
    }
}

impl From<passmanager_sync_protocol::opaque::OpaqueError> for AppError {
    fn from(error: passmanager_sync_protocol::opaque::OpaqueError) -> Self {
        use passmanager_sync_protocol::opaque::OpaqueError as E;
        match error {
            E::InvalidLogin => Self::new("sync_wrong_password", "Неверная почта или пароль"),
            E::Protocol => Self::new("sync_protocol", "Сервер вернул некорректные данные"),
            E::Internal(message) => Self::new("sync_protocol", format!("Ошибка криптографии: {message}")),
        }
    }
}

impl From<keepass::db::DatabaseOpenError> for AppError {
    fn from(e: keepass::db::DatabaseOpenError) -> Self {
        use keepass::db::{DatabaseFormatError, DatabaseOpenError as E};
        use keepass::error::{DatabaseKeyError as K, Kdbx3OpenError, Kdbx4OpenError};

        // В KDBX 3.x нет проверки ключа по MAC: неверный пароль проявляется как ошибка
        // расшифровки или несовпадение хеша блока, что неотличимо от повреждения файла.
        const AMBIGUOUS: &str = "Неверный пароль или файл повреждён";

        match &e {
            E::Key(K::IncorrectKey) => Self::new("wrong_password", "Неверный пароль"),
            E::Key(K::EmptyKey) => Self::invalid("Пароль не задан"),
            E::VersionParse(_) => Self::new("bad_format", "Файл не является базой KeePass (.kdbx)"),
            E::UnsupportedVersion => Self::new("bad_format", "Неподдерживаемая версия формата"),
            E::Cryptography(_) => Self::new("wrong_password", AMBIGUOUS),
            E::Format(DatabaseFormatError::Kdbx3(Kdbx3OpenError::BlockHashMismatch(_))) => {
                Self::new("wrong_password", AMBIGUOUS)
            }
            E::Format(DatabaseFormatError::Kdbx4(Kdbx4OpenError::BlockStream(_))) => {
                Self::new("wrong_password", AMBIGUOUS)
            }
            _ => Self::new("open_failed", format!("Не удалось открыть базу: {e}")),
        }
    }
}

impl From<keepass::db::DatabaseSaveError> for AppError {
    fn from(e: keepass::db::DatabaseSaveError) -> Self {
        Self::new("save_failed", format!("Не удалось сохранить базу: {e}"))
    }
}
