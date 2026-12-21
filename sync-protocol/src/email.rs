//! Почта пользователя: нормализация и хеш для поиска без хранения открытого адреса.

use hmac::{Hmac, KeyInit, Mac};
use sha2::Sha256;

const MAX_EMAIL_LEN: usize = 254;

type HmacSha256 = Hmac<Sha256>;

#[derive(Debug, thiserror::Error)]
pub enum EmailError {
    #[error("Некорректный адрес почты")]
    Invalid,
}

/// Приводит адрес к каноническому виду: без пробелов по краям, в нижнем регистре.
pub fn normalize(email: &str) -> Result<String, EmailError> {
    let normalized = email.trim().to_lowercase();
    let (local, domain) = normalized.split_once('@').ok_or(EmailError::Invalid)?;
    let valid = !local.is_empty()
        && !domain.is_empty()
        && !domain.contains('@')
        && !normalized.chars().any(char::is_whitespace)
        && normalized.len() <= MAX_EMAIL_LEN
        && domain.contains('.');
    if valid { Ok(normalized) } else { Err(EmailError::Invalid) }
}

/// Хеш почты для уникальности и поиска: HMAC-SHA256 с секретом сервера.
pub fn hash(normalized_email: &str, pepper: &[u8]) -> [u8; 32] {
    let mut mac = HmacSha256::new_from_slice(pepper).expect("HMAC принимает ключ любой длины");
    mac.update(normalized_email.as_bytes());
    mac.finalize().into_bytes().into()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalization_trims_and_lowercases() {
        assert_eq!(normalize("  Alice@Example.COM ").expect("адрес"), "alice@example.com");
    }

    #[test]
    fn invalid_addresses_are_rejected() {
        for value in ["", "alice", "alice@", "@example.com", "alice@example", "a b@example.com"] {
            assert!(normalize(value).is_err(), "{value:?}");
        }
    }

    #[test]
    fn hash_depends_on_pepper() {
        let first = hash("alice@example.com", b"pepper-1");
        assert_eq!(first, hash("alice@example.com", b"pepper-1"));
        assert_ne!(first, hash("alice@example.com", b"pepper-2"));
        assert_ne!(first, hash("bob@example.com", b"pepper-1"));
    }
}
