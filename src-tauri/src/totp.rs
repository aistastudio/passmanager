//! Секреты TOTP: генерация случайного секрета и кодирование в Base32.

use crate::error::{AppError, AppResult};

const ALPHABET: &[u8; 32] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZ234567";

/// Кодирует байты в Base32 (RFC 4648) без символов заполнения.
pub fn base32_encode(data: &[u8]) -> String {
    let mut out = String::with_capacity(data.len().div_ceil(5) * 8);
    let mut buffer: u32 = 0;
    let mut bits: u32 = 0;

    for byte in data {
        buffer = (buffer << 8) | u32::from(*byte);
        bits += 8;
        while bits >= 5 {
            let index = ((buffer >> (bits - 5)) & 0b1_1111) as usize;
            out.push(ALPHABET[index] as char);
            bits -= 5;
        }
    }

    if bits > 0 {
        let index = ((buffer << (5 - bits)) & 0b1_1111) as usize;
        out.push(ALPHABET[index] as char);
    }

    out
}

/// Секрет из 20 случайных байт (160 бит) — стандартная длина для TOTP.
pub fn generate_secret() -> AppResult<String> {
    let mut bytes = [0u8; 20];
    getrandom::fill(&mut bytes)
        .map_err(|e| AppError::internal(format!("Ошибка генератора случайных чисел: {e}")))?;
    Ok(base32_encode(&bytes))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn encodes_rfc4648_vectors() {
        assert_eq!(base32_encode(b""), "");
        assert_eq!(base32_encode(b"f"), "MY");
        assert_eq!(base32_encode(b"fo"), "MZXQ");
        assert_eq!(base32_encode(b"foo"), "MZXW6");
        assert_eq!(base32_encode(b"foob"), "MZXW6YQ");
        assert_eq!(base32_encode(b"fooba"), "MZXW6YTB");
        assert_eq!(base32_encode(b"foobar"), "MZXW6YTBOI");
    }

    #[test]
    fn generates_160_bit_secret() {
        let secret = generate_secret().expect("секрет");
        assert_eq!(secret.len(), 32, "20 байт кодируются в 32 символа без заполнения");
        assert!(
            secret.bytes().all(|byte| ALPHABET.contains(&byte)),
            "секрет должен состоять из символов Base32: {secret}"
        );
    }

    #[test]
    fn secrets_differ() {
        assert_ne!(generate_secret().expect("секрет"), generate_secret().expect("секрет"));
    }
}
