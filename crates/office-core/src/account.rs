//! The accounts of the harnesses, as the account probes report them.

use crate::harness::Harness;

/// How a quota with a monthly period is called.
pub const MONTHLY_ALLOWANCE: &str = "Monthly allowance";

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum AccountState {
    Checking,
    /// The probe has no result: the tool is missing, or its answer is not valid.
    Unavailable,
    SignedOut,
    Connected,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Quota {
    /// From 0 to 100.
    pub percent_used: f64,
    /// `None` if the harness did not tell it.
    pub period_seconds: Option<u64>,
    /// Unix time in seconds.
    pub reset_at: Option<i64>,
    /// `None` uses a name from the period.
    pub label: Option<&'static str>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Account {
    pub state: AccountState,
    /// Empty if the harness reports no quota.
    pub quotas: Vec<Quota>,
}

impl Account {
    pub const fn new(state: AccountState) -> Self {
        Self {
            state,
            quotas: Vec::new(),
        }
    }

    /// Is a quota used up? The last reset counts, because all quotas must be open.
    pub fn exhausted(&self, now: i64) -> Option<Exhausted> {
        let mut resets = self
            .quotas
            .iter()
            .filter(|quota| {
                quota.percent_used >= 100.0 && quota.reset_at.is_none_or(|reset| reset > now)
            })
            .map(|quota| quota.reset_at)
            .peekable();
        resets.peek()?;
        // One unknown reset makes the return time unknown.
        let until = resets
            .collect::<Option<Vec<_>>>()
            .and_then(|resets| resets.into_iter().max());
        Some(Exhausted { until })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Exhausted {
    /// Unix time in seconds, if the harness reports it.
    pub until: Option<i64>,
}

/// Does the quota of the account count for this model? The Copilot report does not name the models that use
/// premium requests, and Pi has no quota report.
pub fn quota_applies(harness: Harness, model: &str) -> bool {
    const AGY_QUOTA_MODELS: &str = "gemini-";
    match harness {
        Harness::Codex | Harness::Claude => true,
        Harness::Agy => model.starts_with(AGY_QUOTA_MODELS),
        Harness::Pi | Harness::Copilot => false,
    }
}

/// One line of the account list.
#[derive(Clone, Debug, PartialEq)]
pub struct AccountView {
    pub harness: Harness,
    pub account: Account,
    /// The quota can still arrive after the sign-in state.
    pub checking: bool,
    /// Why the harness cannot start, for example "Install Pi and put pi on PATH.".
    pub unavailable: Option<String>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_last_reset_of_a_used_quota_counts() {
        let quota = |percent_used, reset_at| Quota {
            percent_used,
            period_seconds: None,
            reset_at,
            label: None,
        };
        let account = |quotas| Account {
            state: AccountState::Connected,
            quotas,
        };
        let until = |quotas| account(quotas).exhausted(10).map(|found| found.until);
        assert_eq!(
            until(vec![quota(100.0, Some(20)), quota(100.0, Some(30))]),
            Some(Some(30))
        );
        assert_eq!(until(vec![quota(99.0, Some(20))]), None);
        assert_eq!(until(vec![quota(100.0, Some(5))]), None);
        assert_eq!(
            until(vec![quota(100.0, Some(20)), quota(100.0, None)]),
            Some(None)
        );
        assert!(
            quota_applies(Harness::Agy, "gemini-4-neon") && !quota_applies(Harness::Agy, "other")
        );
    }
}
