//! Fixed-window rate limiting per client and globally.
//!
//! Fixed windows are intentionally simple and predictable. A distributed
//! deployment should move this state to Redis or an API gateway; the interface
//! is small enough to swap.

use std::{
    collections::HashMap,
    sync::Mutex,
    time::{SystemTime, UNIX_EPOCH},
};

#[derive(Debug, Clone, Copy)]
pub struct RateLimitDecision {
    pub allowed: bool,
    pub retry_after_secs: u64,
}

impl RateLimitDecision {
    const ALLOWED: Self = Self {
        allowed: true,
        retry_after_secs: 0,
    };
}

#[derive(Debug, Clone, Copy, Default)]
struct Window {
    minute_epoch: u64,
    minute_count: u32,
    day_epoch: u64,
    day_count: u32,
}

pub struct RateLimiter {
    per_minute: u32,
    per_day: u32,
    global_per_minute: u32,
    clients: Mutex<HashMap<String, Window>>,
    global: Mutex<Window>,
}

impl RateLimiter {
    pub fn new(per_minute: u32, per_day: u32, global_per_minute: u32) -> Self {
        Self {
            per_minute: per_minute.max(1),
            per_day: per_day.max(1),
            global_per_minute: global_per_minute.max(1),
            clients: Mutex::new(HashMap::new()),
            global: Mutex::new(Window::default()),
        }
    }

    pub fn check(&self, client_key: &str) -> RateLimitDecision {
        let now = now_seconds();
        let minute_epoch = now / 60;
        let day_epoch = now / 86_400;

        {
            let mut global = self.global.lock().expect("rate limiter lock");
            refresh(&mut global, minute_epoch, day_epoch, 0, 0);
            if global.minute_count >= self.global_per_minute {
                return RateLimitDecision {
                    allowed: false,
                    retry_after_secs: 60 - (now % 60),
                };
            }
            global.minute_count = global.minute_count.saturating_add(1);
        }

        let mut clients = self.clients.lock().expect("rate limiter lock");
        if clients.len() > 10_000 {
            clients.retain(|_, window| window.day_epoch == day_epoch);
        }

        let window = clients.entry(client_key.to_owned()).or_default();
        refresh(window, minute_epoch, day_epoch, 0, 0);

        if window.minute_count >= self.per_minute {
            return RateLimitDecision {
                allowed: false,
                retry_after_secs: 60 - (now % 60),
            };
        }
        if window.day_count >= self.per_day {
            return RateLimitDecision {
                allowed: false,
                retry_after_secs: 86_400 - (now % 86_400),
            };
        }

        window.minute_count = window.minute_count.saturating_add(1);
        window.day_count = window.day_count.saturating_add(1);
        RateLimitDecision::ALLOWED
    }
}

fn refresh(window: &mut Window, minute_epoch: u64, day_epoch: u64, minute: u32, day: u32) {
    if window.minute_epoch != minute_epoch {
        window.minute_epoch = minute_epoch;
        window.minute_count = minute;
    }
    if window.day_epoch != day_epoch {
        window.day_epoch = day_epoch;
        window.day_count = day;
    }
}

fn now_seconds() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_secs())
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::RateLimiter;

    #[test]
    fn enforces_the_minute_limit() {
        let limiter = RateLimiter::new(2, 10, 100);
        assert!(limiter.check("a").allowed);
        assert!(limiter.check("a").allowed);
        let denied = limiter.check("a");
        assert!(!denied.allowed);
        assert!(denied.retry_after_secs <= 60);
        assert!(limiter.check("b").allowed);
    }

    #[test]
    fn enforces_the_global_limit() {
        let limiter = RateLimiter::new(10, 10, 1);
        assert!(limiter.check("a").allowed);
        assert!(!limiter.check("b").allowed);
    }
}
