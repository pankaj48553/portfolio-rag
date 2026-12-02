//! Daily model-token budget.
//!
//! The estimate is reserved before a provider call so concurrent requests cannot
//! all slip under the limit. Actual usage reconciles the reservation afterwards.

use std::{
    sync::Mutex,
    time::{SystemTime, UNIX_EPOCH},
};

#[derive(Debug, Clone, Copy)]
struct BudgetWindow {
    day_epoch: u64,
    used: u64,
}

pub struct TokenBudget {
    daily_limit: u64,
    inner: Mutex<BudgetWindow>,
}

impl TokenBudget {
    pub fn new(daily_limit: u64) -> Self {
        Self {
            daily_limit: daily_limit.max(1),
            inner: Mutex::new(BudgetWindow {
                day_epoch: 0,
                used: 0,
            }),
        }
    }

    /// Reserves an estimate. Returns seconds until the next UTC day when the
    /// budget is exhausted.
    pub fn reserve(&self, estimated_tokens: u64) -> Result<(), u64> {
        let now = now_seconds();
        let day_epoch = now / 86_400;
        let mut window = self.inner.lock().expect("budget lock");
        if window.day_epoch != day_epoch {
            window.day_epoch = day_epoch;
            window.used = 0;
        }

        if window.used.saturating_add(estimated_tokens) > self.daily_limit {
            return Err(86_400 - (now % 86_400));
        }
        window.used = window.used.saturating_add(estimated_tokens);
        Ok(())
    }

    /// Replaces a reservation with actual usage.
    pub fn settle(&self, reserved: u64, actual: u64) {
        let now = now_seconds();
        let day_epoch = now / 86_400;
        let mut window = self.inner.lock().expect("budget lock");
        if window.day_epoch != day_epoch {
            window.day_epoch = day_epoch;
            window.used = 0;
            return;
        }
        window.used = window.used.saturating_sub(reserved).saturating_add(actual);
    }

    pub fn used_today(&self) -> u64 {
        let now = now_seconds();
        let day_epoch = now / 86_400;
        let window = self.inner.lock().expect("budget lock");
        if window.day_epoch == day_epoch {
            window.used
        } else {
            0
        }
    }

    pub fn daily_limit(&self) -> u64 {
        self.daily_limit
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
    use super::TokenBudget;

    #[test]
    fn refuses_above_the_limit() {
        let budget = TokenBudget::new(100);
        assert!(budget.reserve(60).is_ok());
        assert!(budget.reserve(60).is_err());
        budget.settle(60, 20);
        assert!(budget.reserve(60).is_ok());
    }
}
