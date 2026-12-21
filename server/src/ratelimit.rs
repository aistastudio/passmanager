//! Ограничение частоты запросов: счётчик по ключу в окне в одну минуту.
//!
//! Достаточно для одного процесса сервера; при нескольких экземплярах
//! счётчики не общие, поэтому лимит задаётся с запасом.

use std::collections::HashMap;
use std::sync::Mutex;
use std::time::{Duration, Instant};

const WINDOW: Duration = Duration::from_secs(60);

#[derive(Default)]
pub struct Limiter {
    counters: Mutex<HashMap<String, (Instant, u32)>>,
}

impl Limiter {
    /// Возвращает `true`, если запрос можно выполнить.
    pub fn allow(&self, key: &str, limit: u32) -> bool {
        let now = Instant::now();
        let mut counters = self.counters.lock().unwrap_or_else(|e| e.into_inner());

        // Периодически убираем ключи, которые давно не использовались.
        if counters.len() > 10_000 {
            counters.retain(|_, (started, _)| now.duration_since(*started) < WINDOW);
        }

        let entry = counters.entry(key.to_string()).or_insert((now, 0));
        if now.duration_since(entry.0) >= WINDOW {
            *entry = (now, 0);
        }
        if entry.1 >= limit {
            return false;
        }
        entry.1 += 1;
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn limit_is_enforced_per_key() {
        let limiter = Limiter::default();
        assert!(limiter.allow("a", 2));
        assert!(limiter.allow("a", 2));
        assert!(!limiter.allow("a", 2));
        assert!(limiter.allow("b", 2), "у другого ключа свой счётчик");
    }
}
