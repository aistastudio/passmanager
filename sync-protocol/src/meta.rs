//! Шифрование метаданных: названий баз и устройств.
//!
//! Ключ выводится из `export_key`, который клиент получает при входе OPAQUE.
//! Сервер видит только зашифрованные строки.

use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use chacha20poly1305::aead::{Aead, KeyInit, Payload};
use chacha20poly1305::{Key, XChaCha20Poly1305, XNonce};
use hkdf::Hkdf;
use sha2::Sha256;

/// Информационная строка HKDF: при смене формата ключа меняется и она.
const METADATA_INFO: &[u8] = b"passmanager metadata v1";
const NONCE_LEN: usize = 24;

#[derive(Debug, thiserror::Error)]
pub enum MetaError {
    #[error("Не удалось расшифровать метаданные")]
    Decrypt,
    #[error("Некорректный формат метаданных")]
    Format,
}

/// Ключ шифрования метаданных: HKDF-SHA256 от `export_key`.
pub fn metadata_key(export_key: &[u8]) -> [u8; 32] {
    let hkdf = Hkdf::<Sha256>::new(None, export_key);
    let mut key = [0u8; 32];
    hkdf.expand(METADATA_INFO, &mut key)
        .expect("32 байта — допустимая длина вывода HKDF");
    key
}

/// Шифрует строку: результат — base64 от `nonce || ciphertext`.
/// `aad` привязывает значение к контексту (например, к идентификатору базы).
pub fn encrypt(key: &[u8; 32], aad: &[u8], plaintext: &[u8]) -> String {
    let cipher = XChaCha20Poly1305::new(&Key::try_from(&key[..]).expect("длина ключа — 32 байта"));
    let nonce: [u8; NONCE_LEN] = rand::random();
    let ciphertext = cipher
        .encrypt(
            &XNonce::try_from(&nonce[..]).expect("длина nonce — 24 байта"),
            Payload {
                msg: plaintext,
                aad,
            },
        )
        .expect("шифрование не может провалиться на допустимых данных");
    let mut encoded = nonce.to_vec();
    encoded.extend_from_slice(&ciphertext);
    STANDARD.encode(encoded)
}

pub fn decrypt(key: &[u8; 32], aad: &[u8], encoded: &str) -> Result<Vec<u8>, MetaError> {
    let raw = STANDARD.decode(encoded).map_err(|_| MetaError::Format)?;
    if raw.len() <= NONCE_LEN {
        return Err(MetaError::Format);
    }
    let (nonce, ciphertext) = raw.split_at(NONCE_LEN);
    let nonce = XNonce::try_from(nonce).map_err(|_| MetaError::Format)?;
    let cipher = XChaCha20Poly1305::new(&Key::try_from(&key[..]).expect("длина ключа — 32 байта"));
    cipher
        .decrypt(
            &nonce,
            Payload {
                msg: ciphertext,
                aad,
            },
        )
        .map_err(|_| MetaError::Decrypt)
}

/// Зашифрованное название: `aad` — идентификатор объекта на сервере.
pub fn encrypt_name(key: &[u8; 32], aad: &[u8], name: &str) -> String {
    encrypt(key, aad, name.as_bytes())
}

pub fn decrypt_name(key: &[u8; 32], aad: &[u8], encoded: &str) -> Result<String, MetaError> {
    let bytes = decrypt(key, aad, encoded)?;
    String::from_utf8(bytes).map_err(|_| MetaError::Format)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn name_roundtrip() {
        let key = metadata_key(b"export-key");
        let encoded = encrypt_name(&key, b"vault:1", "Мои пароли");
        assert_ne!(encoded, "Мои пароли");
        assert_eq!(decrypt_name(&key, b"vault:1", &encoded).expect("расшифровка"), "Мои пароли");
    }

    #[test]
    fn another_key_or_context_cannot_decrypt() {
        let key = metadata_key(b"export-key");
        let other = metadata_key(b"another-export-key");
        let encoded = encrypt_name(&key, b"vault:1", "Мои пароли");
        assert!(decrypt_name(&other, b"vault:1", &encoded).is_err());
        assert!(decrypt_name(&key, b"vault:2", &encoded).is_err());
    }

    #[test]
    fn key_derivation_is_deterministic_and_separated() {
        assert_eq!(metadata_key(b"k"), metadata_key(b"k"));
        assert_ne!(metadata_key(b"k"), metadata_key(b"k2"));
    }
}
