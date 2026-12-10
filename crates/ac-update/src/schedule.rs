//! Pure scheduling policy for the optional automatic monthly check.

/// The user must have been idle this long (ms) before an automatic check may start.
pub const MIN_IDLE_MS: u64 = 10 * 60 * 1000;
/// Automatic checks are skipped while system memory use is at or above this percentage.
pub const MAX_MEMORY_USED_PERCENT: f32 = 80.0;
/// After a failed automatic check, wait this long before trying again.
pub const RETRY_BACKOFF_SECS: u64 = 24 * 60 * 60;

/// Inputs to the automatic-check decision (explicit so the policy is deterministic).
#[derive(Debug, Clone, Copy)]
pub struct AutoCheckInputs {
    pub enabled: bool,
    /// A manifest URL and at least one trusted key are configured.
    pub configured: bool,
    pub now_unix: u64,
    pub last_check_unix: Option<u64>,
    pub next_retry_unix: Option<u64>,
    pub interval_days: u16,
    pub user_idle_ms: u64,
    pub memory_used_percent: f32,
}

/// Whether an automatic check should start now. Never true unless the user enabled it AND an
/// update source and trusted key are configured.
pub fn auto_check_due(i: &AutoCheckInputs) -> bool {
    if !i.enabled || !i.configured {
        return false;
    }
    if i.next_retry_unix.is_some_and(|t| i.now_unix < t) {
        return false;
    }
    let interval = u64::from(i.interval_days) * 86_400;
    if i.last_check_unix
        .is_some_and(|t| i.now_unix.saturating_sub(t) < interval)
    {
        return false;
    }
    i.user_idle_ms >= MIN_IDLE_MS && i.memory_used_percent < MAX_MEMORY_USED_PERCENT
}

#[cfg(test)]
mod tests {
    use super::*;

    const DAY: u64 = 86_400;

    fn base() -> AutoCheckInputs {
        AutoCheckInputs {
            enabled: true,
            configured: true,
            now_unix: 100 * DAY,
            last_check_unix: None,
            next_retry_unix: None,
            interval_days: 30,
            user_idle_ms: MIN_IDLE_MS,
            memory_used_percent: 40.0,
        }
    }

    #[test]
    fn never_runs_unless_enabled_and_configured() {
        assert!(!auto_check_due(&AutoCheckInputs {
            enabled: false,
            user_idle_ms: u64::MAX,
            ..base()
        }));
        assert!(!auto_check_due(&AutoCheckInputs {
            configured: false,
            user_idle_ms: u64::MAX,
            ..base()
        }));
    }

    #[test]
    fn monthly_idle_and_low_memory_conditions() {
        let b = base();
        assert!(auto_check_due(&b));
        assert!(!auto_check_due(&AutoCheckInputs {
            last_check_unix: Some(b.now_unix - 10 * DAY),
            ..b
        }));
        assert!(auto_check_due(&AutoCheckInputs {
            last_check_unix: Some(b.now_unix - 31 * DAY),
            ..b
        }));
        assert!(
            !auto_check_due(&AutoCheckInputs {
                user_idle_ms: MIN_IDLE_MS - 1,
                ..b
            }),
            "user active"
        );
        assert!(
            !auto_check_due(&AutoCheckInputs {
                memory_used_percent: 90.0,
                ..b
            }),
            "memory busy"
        );
        assert!(
            !auto_check_due(&AutoCheckInputs {
                next_retry_unix: Some(b.now_unix + 100),
                ..b
            }),
            "backoff"
        );
    }
}
