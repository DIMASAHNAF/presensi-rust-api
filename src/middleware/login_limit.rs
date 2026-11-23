#![forbid(unsafe_code)]

use std::collections::HashMap;
use std::sync::Mutex;
use std::time::{Duration, Instant};

const MAX_LOGIN_LIMITER_ENTRIES: usize = 10_000;

struct LoginWindow {
    count: usize,
    reset: Instant,
}

/// Bounded fixed-window login rate limiter keyed by client IP and normalized identifier.
/// Matches `presensi-go-api/internal/middleware/login_limit.go`.
pub struct LoginLimiter {
    max: usize,
    window: Duration,
    entries: Mutex<HashMap<String, LoginWindow>>,
}

impl LoginLimiter {
    pub fn new(max: usize, window: Duration) -> Self {
        Self {
            max: max.max(1),
            window: if window.is_zero() {
                Duration::from_secs(60)
            } else {
                window
            },
            entries: Mutex::new(HashMap::new()),
        }
    }

    fn key(ip: &str, identifier: &str) -> String {
        let normalized: String = identifier
            .split_whitespace()
            .collect::<String>()
            .to_lowercase();
        format!("{ip}\x00{normalized}")
    }

    pub fn allow(&self, ip: &str, identifier: &str) -> bool {
        self.allow_at(ip, identifier, Instant::now())
    }

    pub fn allow_at(&self, ip: &str, identifier: &str, now: Instant) -> bool {
        let key = Self::key(ip, identifier);
        let mut map = match self.entries.lock() {
            Ok(guard) => guard,
            Err(poisoned) => poisoned.into_inner(),
        };
        if map.len() >= MAX_LOGIN_LIMITER_ENTRIES {
            map.retain(|_, v| now < v.reset);
        }
        match map.get_mut(&key) {
            Some(entry) if now < entry.reset => {
                if entry.count >= self.max {
                    return false;
                }
                entry.count += 1;
                true
            }
            Some(entry) => {
                entry.count = 1;
                entry.reset = now + self.window;
                true
            }
            None => {
                if map.len() >= MAX_LOGIN_LIMITER_ENTRIES {
                    return false;
                }
                map.insert(
                    key,
                    LoginWindow {
                        count: 1,
                        reset: now + self.window,
                    },
                );
                true
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn enforces_fixed_window_rate_limit() {
        let limiter = LoginLimiter::new(3, Duration::from_secs(60));
        let t0 = Instant::now();
        assert!(limiter.allow_at("1.2.3.4", "001234", t0));
        assert!(limiter.allow_at("1.2.3.4", " 001234 ", t0));
        assert!(limiter.allow_at("1.2.3.4", "001234", t0));
        assert!(!limiter.allow_at("1.2.3.4", "001234", t0));
        assert!(limiter.allow_at("1.2.3.4", "001234", t0 + Duration::from_secs(61)));
    }
}
