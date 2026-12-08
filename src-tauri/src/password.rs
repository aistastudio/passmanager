use crate::dto::PasswordOptions;
use crate::error::{AppError, AppResult};

const UPPER: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZ";
const LOWER: &[u8] = b"abcdefghijklmnopqrstuvwxyz";
const DIGITS: &[u8] = b"0123456789";
const SYMBOLS: &[u8] = b"!@#$%^&*()-_=+[]{};:,.?";
const AMBIGUOUS: &[u8] = b"0O1lI";

/// Генерирует пароль из криптостойкого ГСЧ: по одному символу из каждого
/// выбранного набора, остальное — из объединения, затем перемешивание.
pub fn generate(opts: &PasswordOptions) -> AppResult<String> {
    let length = opts.length.clamp(4, 128);

    let filter = |set: &[u8]| -> Vec<u8> {
        if opts.exclude_ambiguous {
            set.iter().copied().filter(|b| !AMBIGUOUS.contains(b)).collect()
        } else {
            set.to_vec()
        }
    };

    let mut classes: Vec<Vec<u8>> = Vec::new();
    if opts.uppercase {
        classes.push(filter(UPPER));
    }
    if opts.lowercase {
        classes.push(filter(LOWER));
    }
    if opts.digits {
        classes.push(filter(DIGITS));
    }
    if opts.symbols {
        classes.push(filter(SYMBOLS));
    }
    if classes.is_empty() || classes.iter().any(|c| c.is_empty()) {
        return Err(AppError::invalid("Выберите хотя бы один набор символов"));
    }

    let all: Vec<u8> = classes.iter().flatten().copied().collect();
    let mut out: Vec<u8> = Vec::with_capacity(length);
    for class in &classes {
        out.push(pick(class)?);
    }
    while out.len() < length {
        out.push(pick(&all)?);
    }

    for i in (1..out.len()).rev() {
        let j = (next_u32()? as u64 * (i as u64 + 1)) >> 32;
        out.swap(i, j as usize);
    }

    String::from_utf8(out).map_err(|_| AppError::internal("Ошибка генерации пароля"))
}

fn next_u32() -> AppResult<u32> {
    let mut buf = [0u8; 4];
    getrandom::fill(&mut buf).map_err(|e| AppError::internal(format!("Ошибка генератора случайных чисел: {e}")))?;
    Ok(u32::from_le_bytes(buf))
}

fn pick(set: &[u8]) -> AppResult<u8> {
    let n = set.len() as u64;
    let idx = (next_u32()? as u64 * n) >> 32;
    Ok(set[idx as usize])
}

#[cfg(test)]
mod tests {
    use super::*;

    fn opts(length: usize) -> PasswordOptions {
        PasswordOptions {
            length,
            uppercase: true,
            lowercase: true,
            digits: true,
            symbols: true,
            exclude_ambiguous: false,
        }
    }

    #[test]
    fn generates_requested_length() {
        for length in [4, 8, 20, 64, 128] {
            assert_eq!(generate(&opts(length)).unwrap().len(), length);
        }
    }

    #[test]
    fn includes_every_selected_class() {
        let password = generate(&opts(16)).unwrap();
        assert!(password.bytes().any(|b| UPPER.contains(&b)));
        assert!(password.bytes().any(|b| LOWER.contains(&b)));
        assert!(password.bytes().any(|b| DIGITS.contains(&b)));
        assert!(password.bytes().any(|b| SYMBOLS.contains(&b)));
    }

    #[test]
    fn excludes_ambiguous_characters() {
        let password = generate(&PasswordOptions { exclude_ambiguous: true, ..opts(64) }).unwrap();
        assert!(!password.bytes().any(|b| AMBIGUOUS.contains(&b)));
    }

    #[test]
    fn rejects_empty_charset() {
        let result = generate(&PasswordOptions {
            length: 16,
            uppercase: false,
            lowercase: false,
            digits: false,
            symbols: false,
            exclude_ambiguous: false,
        });
        assert!(result.is_err());
    }
}
