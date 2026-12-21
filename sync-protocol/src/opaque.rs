//! OPAQUE (RFC 9807): регистрация и вход по паролю без раскрытия пароля серверу.
//!
//! Сервер хранит только парольную запись OPAQUE. При входе клиент и сервер
//! получают общий сессионный ключ, а клиент — `export_key`, из которого выводится
//! ключ шифрования метаданных (названий баз и устройств).

use opaque_ke::argon2::{Algorithm, Argon2, Params, Version};
use opaque_ke::errors::ProtocolError;
use rand::rand_core::UnwrapErr;
use rand::rngs::SysRng;
use opaque_ke::{
    CipherSuite, ClientLogin, ClientLoginFinishParameters, ClientRegistration,
    ClientRegistrationFinishParameters, CredentialFinalization, CredentialRequest, CredentialResponse,
    Identifiers, RegistrationRequest, RegistrationResponse, RegistrationUpload, Ristretto255,
    ServerLogin, ServerLoginParameters, ServerRegistration, ServerSetup, TripleDh,
};
use sha2::Sha512;

/// Набор примитивов: Ristretto255 для OPRF и обмена ключами, SHA-512, Argon2id.
pub struct Suite;

impl CipherSuite for Suite {
    type OprfCs = Ristretto255;
    type KeyExchange = TripleDh<Ristretto255, Sha512>;
    type Ksf = Argon2<'static>;
}

/// Идентификатор сервера: привязан к парольной записи и сессионному ключу.
pub const SERVER_ID: &[u8] = b"passmanager-sync";
/// Контекст обмена ключами: клиент и сервер должны передавать одно и то же значение.
pub const CONTEXT: &[u8] = b"passmanager-sync v1";

#[derive(Debug, thiserror::Error)]
pub enum OpaqueError {
    #[error("Некорректные данные протокола")]
    Protocol,
    #[error("Неверный пароль")]
    InvalidLogin,
    #[error("Ошибка криптографии: {0}")]
    Internal(String),
}

fn protocol(error: ProtocolError) -> OpaqueError {
    match error {
        ProtocolError::InvalidLoginError => OpaqueError::InvalidLogin,
        other => OpaqueError::Internal(other.to_string()),
    }
}

fn rng() -> UnwrapErr<SysRng> {
    UnwrapErr(SysRng)
}

/// Argon2id: 64 МиБ памяти, 3 прохода, 4 потока — как у мастер-паролей баз.
fn ksf() -> Argon2<'static> {
    let params = Params::new(64 * 1024, 3, 4, None).expect("допустимые параметры Argon2");
    Argon2::new(Algorithm::Argon2id, Version::V0x13, params)
}

fn identifiers(email: &str) -> Identifiers<'_> {
    Identifiers {
        client: Some(email.as_bytes()),
        server: Some(SERVER_ID),
    }
}

fn server_login_parameters(email: &str) -> ServerLoginParameters<'_, '_> {
    ServerLoginParameters {
        context: Some(CONTEXT),
        identifiers: identifiers(email),
    }
}

// --- Сервер ---

/// Создаёт ключевой материал сервера (сериализованный `ServerSetup`).
pub fn generate_server_setup() -> Vec<u8> {
    ServerSetup::<Suite>::new(&mut rng()).serialize().to_vec()
}

pub fn load_server_setup(bytes: &[u8]) -> Result<ServerSetup<Suite>, OpaqueError> {
    ServerSetup::<Suite>::deserialize(bytes).map_err(protocol)
}

/// Ответ сервера на запрос регистрации.
pub fn registration_start(
    setup: &ServerSetup<Suite>,
    request: &[u8],
    email: &str,
) -> Result<Vec<u8>, OpaqueError> {
    let request = RegistrationRequest::<Suite>::deserialize(request).map_err(protocol)?;
    let result = ServerRegistration::<Suite>::start(setup, request, email.as_bytes()).map_err(protocol)?;
    Ok(result.message.serialize().to_vec())
}

/// Парольная запись, которую сервер сохраняет для пользователя.
pub fn registration_finish(upload: &[u8]) -> Result<Vec<u8>, OpaqueError> {
    let upload = RegistrationUpload::<Suite>::deserialize(upload).map_err(protocol)?;
    Ok(ServerRegistration::<Suite>::finish(upload).serialize().to_vec())
}

pub struct ServerLoginStart {
    /// Ответ клиенту.
    pub response: Vec<u8>,
    /// Состояние, которое сервер хранит до завершения входа.
    pub state: Vec<u8>,
}

/// Начало входа. Если парольной записи нет, передайте `None`: ответ будет
/// неотличим от ответа существующему пользователю.
pub fn login_start(
    setup: &ServerSetup<Suite>,
    password_file: Option<&[u8]>,
    request: &[u8],
    email: &str,
) -> Result<ServerLoginStart, OpaqueError> {
    let request = CredentialRequest::<Suite>::deserialize(request).map_err(protocol)?;
    let file = match password_file {
        Some(bytes) => Some(ServerRegistration::<Suite>::deserialize(bytes).map_err(protocol)?),
        None => None,
    };
    let result = ServerLogin::<Suite>::start(
        &mut rng(),
        setup,
        file,
        request,
        email.as_bytes(),
        server_login_parameters(email),
    )
    .map_err(protocol)?;
    Ok(ServerLoginStart {
        response: result.message.serialize().to_vec(),
        state: result.state.serialize().to_vec(),
    })
}

/// Завершение входа: возвращает сессионный ключ, общий с клиентом.
pub fn login_finish(state: &[u8], finalization: &[u8], email: &str) -> Result<Vec<u8>, OpaqueError> {
    let state = ServerLogin::<Suite>::deserialize(state).map_err(protocol)?;
    let finalization = CredentialFinalization::<Suite>::deserialize(finalization).map_err(protocol)?;
    let result = state
        .finish(finalization, server_login_parameters(email))
        .map_err(protocol)?;
    Ok(result.session_key.to_vec())
}

// --- Клиент ---

pub struct RegistrationResult {
    /// Сообщение, которое клиент отправляет серверу.
    pub upload: Vec<u8>,
    /// Ключ для шифрования метаданных; сервер его не знает.
    pub export_key: Vec<u8>,
    /// Публичный ключ сервера: клиент запоминает его и сверяет при входе.
    pub server_public_key: Vec<u8>,
}

pub struct LoginResult {
    pub finalization: Vec<u8>,
    pub export_key: Vec<u8>,
    pub server_public_key: Vec<u8>,
    pub session_key: Vec<u8>,
}

/// Первый шаг регистрации: `(запрос серверу, состояние клиента)`.
pub fn client_registration_start(password: &[u8]) -> Result<(Vec<u8>, Vec<u8>), OpaqueError> {
    let start = ClientRegistration::<Suite>::start(&mut rng(), password).map_err(protocol)?;
    Ok((start.message.serialize().to_vec(), start.state.serialize().to_vec()))
}

pub fn client_registration_finish(
    password: &[u8],
    state: &[u8],
    response: &[u8],
    email: &str,
) -> Result<RegistrationResult, OpaqueError> {
    let state = ClientRegistration::<Suite>::deserialize(state).map_err(protocol)?;
    let response = RegistrationResponse::<Suite>::deserialize(response).map_err(protocol)?;
    let ksf = ksf();
    let params = ClientRegistrationFinishParameters::new(identifiers(email), Some(&ksf));
    let result = state
        .finish(&mut rng(), password, response, params)
        .map_err(protocol)?;
    Ok(RegistrationResult {
        upload: result.message.serialize().to_vec(),
        export_key: result.export_key.to_vec(),
        server_public_key: result.server_s_pk.serialize().to_vec(),
    })
}

/// Первый шаг входа: `(запрос серверу, состояние клиента)`.
pub fn client_login_start(password: &[u8]) -> Result<(Vec<u8>, Vec<u8>), OpaqueError> {
    let start = ClientLogin::<Suite>::start(&mut rng(), password).map_err(protocol)?;
    Ok((start.message.serialize().to_vec(), start.state.serialize().to_vec()))
}

pub fn client_login_finish(
    password: &[u8],
    state: &[u8],
    response: &[u8],
    email: &str,
) -> Result<LoginResult, OpaqueError> {
    let state = ClientLogin::<Suite>::deserialize(state).map_err(protocol)?;
    let response = CredentialResponse::<Suite>::deserialize(response).map_err(protocol)?;
    let ksf = ksf();
    let params = ClientLoginFinishParameters::new(Some(CONTEXT), identifiers(email), Some(&ksf));
    let result = state
        .finish(&mut rng(), password, response, params)
        .map_err(protocol)?;
    Ok(LoginResult {
        finalization: result.message.serialize().to_vec(),
        export_key: result.export_key.to_vec(),
        server_public_key: result.server_s_pk.serialize().to_vec(),
        session_key: result.session_key.to_vec(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const EMAIL: &str = "alice@example.com";
    const PASSWORD: &[u8] = b"correct horse battery staple";

    fn register(setup: &ServerSetup<Suite>, password: &[u8]) -> (Vec<u8>, RegistrationResult) {
        let (request, state) = client_registration_start(password).expect("старт регистрации");
        let response = registration_start(setup, &request, EMAIL).expect("ответ сервера");
        let result = client_registration_finish(password, &state, &response, EMAIL).expect("завершение");
        let file = registration_finish(&result.upload).expect("парольная запись");
        (file, result)
    }

    #[test]
    fn registration_then_login_shares_keys() {
        let setup = load_server_setup(&generate_server_setup()).expect("настройка сервера");
        let (file, registration) = register(&setup, PASSWORD);

        let (request, state) = client_login_start(PASSWORD).expect("старт входа");
        let start = login_start(&setup, Some(&file), &request, EMAIL).expect("ответ сервера");
        let login = client_login_finish(PASSWORD, &state, &start.response, EMAIL).expect("завершение входа");
        let session = login_finish(&start.state, &login.finalization, EMAIL).expect("сессия");

        assert_eq!(session, login.session_key, "сессионные ключи совпадают");
        assert_eq!(registration.export_key, login.export_key, "export_key совпадает");
        assert_eq!(
            registration.server_public_key, login.server_public_key,
            "публичный ключ сервера тот же"
        );
    }

    #[test]
    fn wrong_password_is_rejected() {
        let setup = load_server_setup(&generate_server_setup()).expect("настройка сервера");
        let (file, _) = register(&setup, PASSWORD);

        let (request, state) = client_login_start(b"wrong password").expect("старт входа");
        let start = login_start(&setup, Some(&file), &request, EMAIL).expect("ответ сервера");
        let error = client_login_finish(b"wrong password", &state, &start.response, EMAIL)
            .err()
            .expect("вход должен провалиться");
        assert!(matches!(error, OpaqueError::InvalidLogin), "{error}");
    }

    #[test]
    fn unknown_user_gets_indistinguishable_response() {
        let setup = load_server_setup(&generate_server_setup()).expect("настройка сервера");

        let (request, state) = client_login_start(PASSWORD).expect("старт входа");
        // Парольной записи нет: сервер отвечает так же, как существующему пользователю.
        let start = login_start(&setup, None, &request, EMAIL).expect("ответ сервера");
        let error = client_login_finish(PASSWORD, &state, &start.response, EMAIL)
            .err()
            .expect("вход должен провалиться");
        assert!(matches!(error, OpaqueError::InvalidLogin), "{error}");
    }

    #[test]
    fn identifiers_are_bound_to_the_account() {
        let setup = load_server_setup(&generate_server_setup()).expect("настройка сервера");
        let (file, _) = register(&setup, PASSWORD);

        // Вход с тем же паролем, но под чужой почтой не проходит.
        let (request, state) = client_login_start(PASSWORD).expect("старт входа");
        let start = login_start(&setup, Some(&file), &request, "bob@example.com").expect("ответ сервера");
        assert!(client_login_finish(PASSWORD, &state, &start.response, "bob@example.com").is_err());
    }

    #[test]
    fn server_setup_survives_serialization() {
        let bytes = generate_server_setup();
        let first = load_server_setup(&bytes).expect("первая загрузка");
        let second = load_server_setup(&bytes).expect("вторая загрузка");
        let (file, _) = register(&first, PASSWORD);

        let (request, state) = client_login_start(PASSWORD).expect("старт входа");
        let start = login_start(&second, Some(&file), &request, EMAIL).expect("ответ сервера");
        assert!(client_login_finish(PASSWORD, &state, &start.response, EMAIL).is_ok());
    }
}
