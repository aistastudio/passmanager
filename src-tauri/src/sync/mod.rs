//! Облачная синхронизация баз: клиент сервера, локальное состояние и движок.
//!
//! Сервер хранит зашифрованные файлы KDBX и ничего не знает об их содержимом.
//! Все решения о слиянии принимает клиент.

pub mod client;
pub mod commands;
pub mod conflict;
pub mod credentials;
pub mod engine;
pub mod session;
pub mod state;

use sha2::{Digest, Sha256};

pub fn sha256_hex(data: &[u8]) -> String {
    let mut hasher = Sha256::new();
    hasher.update(data);
    hex::encode(hasher.finalize())
}
