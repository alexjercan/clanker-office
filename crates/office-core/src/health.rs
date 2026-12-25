//! The texts of the settings window about accounts, quotas and dictation.

use jiff::Timestamp;
use jiff::tz::TimeZone;

use crate::account::{AccountState, AccountView, Quota};
use crate::api::{VoiceCheck, VoiceView};
use crate::harness::Harness;
use crate::models::ModelCatalog;

/// A problem that the user can see, or no problem.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Health {
    pub issue: Option<String>,
    /// The issue can go away without the user.
    pub checking: bool,
}

impl Health {
    fn issue(text: impl Into<String>) -> Self {
        Self {
            issue: Some(text.into()),
            checking: false,
        }
    }

    fn checking(text: &str) -> Self {
        Self {
            checking: true,
            ..Self::issue(text)
        }
    }

    pub const fn is_good(&self) -> bool {
        self.issue.is_none()
    }
}

/// `models_warning` tells why the model catalog is not usable.
pub fn account_health(
    view: &AccountView,
    models: &ModelCatalog,
    models_warning: Option<&str>,
) -> Health {
    if let Some(missing) = &view.unavailable {
        return Health::issue(missing);
    }
    let is_pi = view.harness == Harness::Pi;
    if is_pi && let Some(warning) = models_warning {
        return Health::issue(warning);
    }
    if is_pi && models.models(Harness::Pi).is_empty() {
        return Health::issue("Add a Pi model in Settings.");
    }
    match (view.account.state, view.harness) {
        (AccountState::Connected, _) => Health::default(),
        (AccountState::Checking, Harness::Pi) => {
            Health::checking("Checking Pi model configuration...")
        }
        (AccountState::Checking, _) => Health::checking("Checking sign-in..."),
        (AccountState::SignedOut, Harness::Pi) => {
            Health::issue("Configure credentials for a listed model in Pi.")
        }
        (AccountState::SignedOut, Harness::Copilot) => {
            Health::issue("Run copilot login, then reopen Settings.")
        }
        (AccountState::SignedOut, _) => {
            Health::issue("Sign in with the CLI, then reopen Settings.")
        }
        (AccountState::Unavailable, Harness::Pi) => {
            Health::issue("Check the listed model configuration in Pi.")
        }
        (AccountState::Unavailable, _) => {
            Health::issue("Account check failed. Check the CLI and reopen Settings.")
        }
    }
}

pub fn recorder_health(voice: &VoiceView) -> Health {
    Health {
        issue: voice.recorder_unavailable.clone(),
        checking: false,
    }
}

pub fn microphone_health(voice: &VoiceView) -> Health {
    match &voice.microphone {
        VoiceCheck::Checking => Health::checking("Checking the default microphone..."),
        VoiceCheck::Ready => Health::default(),
        VoiceCheck::Failed(error) => Health::issue(error),
        VoiceCheck::NotChecked => Health::issue("Microphone not detected."),
    }
}

pub fn speech_health(voice: &VoiceView) -> Health {
    if let Some(warning) = &voice.warning {
        return Health::issue(warning);
    }
    match &voice.check {
        VoiceCheck::Checking => Health::checking("Checking speech-to-text..."),
        VoiceCheck::Ready => Health::default(),
        VoiceCheck::Failed(error) => Health::issue(error),
        VoiceCheck::NotChecked => Health::issue("Speech-to-text endpoint not configured."),
    }
}

/// The first problem of all parts of dictation.
pub fn dictation_health(voice: &VoiceView) -> Health {
    [recorder_health, microphone_health, speech_health]
        .into_iter()
        .map(|check| check(voice))
        .find(|health| !health.is_good())
        .unwrap_or_default()
}

/// "Weekly limit", "5-hour limit", or the own name of the quota.
pub fn quota_period(quota: &Quota) -> String {
    const MINUTE: u64 = 60;
    const HOUR: u64 = 60 * MINUTE;
    const DAY: u64 = 24 * HOUR;
    const WEEK: u64 = 7 * DAY;
    if let Some(label) = quota.label {
        return label.to_owned();
    }
    match quota.period_seconds {
        None | Some(0) => "Usage limit".to_owned(),
        Some(WEEK) => "Weekly limit".to_owned(),
        Some(seconds) => {
            let units = [(DAY, "day"), (HOUR, "hour"), (MINUTE, "min"), (1, "sec")];
            let (size, name) = units
                .into_iter()
                .find(|(size, _)| seconds.is_multiple_of(*size))
                .unwrap_or((1, "sec"));
            format!("{}-{name} limit", seconds / size)
        }
    }
}

/// "Resets at 14:05" for today, with the date for another day. `None` if the harness did not tell the time.
pub fn quota_reset(quota: &Quota, now: i64) -> Option<String> {
    reset_in(quota, now, TimeZone::system())
}

fn reset_in(quota: &Quota, now: i64, zone: TimeZone) -> Option<String> {
    let local = |at| {
        Timestamp::from_second(at)
            .ok()
            .map(|time| time.to_zoned(zone.clone()))
    };
    let reset = local(quota.reset_at.filter(|at| *at > 0)?)?;
    let format = match local(now) {
        Some(today) if today.date() == reset.date() => "Resets at %H:%M",
        Some(today) if today.year() == reset.year() => "Resets %a, %b %d %H:%M",
        _ => "Resets %Y-%m-%d %H:%M",
    };
    Some(reset.strftime(format).to_string())
}

/// The part of the period that is over, from 0 to 1.
pub fn quota_elapsed(quota: &Quota, now: i64) -> Option<f64> {
    let period = quota.period_seconds.filter(|period| *period > 0)?;
    let reset = quota.reset_at.filter(|at| *at > 0)?;
    // The reset is the end of the period.
    let part = 1.0 - (reset as f64 - now as f64) / period as f64;
    Some(part.clamp(0.0, 1.0))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::account::{Account, MONTHLY_ALLOWANCE};

    const NOON: i64 = 1_797_422_400; // 2026-12-16 12:00 UTC

    fn quota(period_seconds: Option<u64>, reset_at: Option<i64>) -> Quota {
        Quota {
            percent_used: 0.0,
            period_seconds,
            reset_at,
            label: None,
        }
    }

    #[test]
    fn a_period_has_its_largest_unit() {
        for (seconds, text) in [
            (None, "Usage limit"),
            (Some(0), "Usage limit"),
            (Some(604_800), "Weekly limit"),
            (Some(1_209_600), "14-day limit"),
            (Some(86_400), "1-day limit"),
            (Some(18_000), "5-hour limit"),
            (Some(5_400), "90-min limit"),
            (Some(61), "61-sec limit"),
        ] {
            assert_eq!(quota_period(&quota(seconds, None)), text);
        }
        let monthly = Quota {
            label: Some(MONTHLY_ALLOWANCE),
            ..quota(None, None)
        };
        assert_eq!(quota_period(&monthly), "Monthly allowance");
    }

    #[test]
    fn a_reset_shows_only_the_necessary_date() {
        let text = |at| reset_in(&quota(None, at), NOON, TimeZone::UTC);
        assert_eq!(text(None), None);
        assert_eq!(text(Some(0)), None);
        assert_eq!(text(Some(NOON + 7_500)).unwrap(), "Resets at 14:05");
        assert_eq!(
            text(Some(NOON + 86_400)).unwrap(),
            "Resets Thu, Dec 17 12:00"
        );
        assert_eq!(
            text(Some(NOON + 20 * 86_400)).unwrap(),
            "Resets 2027-01-05 12:00"
        );
    }

    #[test]
    fn the_elapsed_part_has_limits() {
        let part = |reset| quota_elapsed(&quota(Some(100), Some(reset)), 1000);
        assert_eq!(part(1025), Some(0.75));
        assert_eq!(part(2000), Some(0.0));
        assert_eq!(part(900), Some(1.0));
        assert_eq!(quota_elapsed(&quota(None, Some(5)), 1), None);
        assert_eq!(quota_elapsed(&quota(Some(5), None), 1), None);
    }

    #[test]
    fn each_account_state_has_its_text() {
        let models = ModelCatalog::default();
        let check = |harness, state, unavailable: Option<&str>, warning| {
            let view = AccountView {
                harness,
                account: Account::new(state),
                checking: false,
                unavailable: unavailable.map(str::to_owned),
            };
            account_health(&view, &models, warning)
        };
        let text = |harness, state| check(harness, state, None, None).issue.unwrap_or_default();
        use AccountState::*;
        assert_eq!(text(Harness::Claude, Connected), "");
        assert_eq!(text(Harness::Codex, Checking), "Checking sign-in...");
        assert!(check(Harness::Codex, Checking, None, None).checking);
        assert_eq!(
            text(Harness::Agy, SignedOut),
            "Sign in with the CLI, then reopen Settings."
        );
        assert_eq!(
            text(Harness::Copilot, SignedOut),
            "Run copilot login, then reopen Settings."
        );
        assert_eq!(
            text(Harness::Claude, Unavailable),
            "Account check failed. Check the CLI and reopen Settings."
        );
        assert_eq!(text(Harness::Pi, Connected), "Add a Pi model in Settings.");
        let issue = |unavailable, warning| {
            check(Harness::Pi, Connected, unavailable, warning)
                .issue
                .unwrap()
        };
        assert_eq!(issue(None, Some("Bad file.")), "Bad file.");
        assert_eq!(issue(Some("Install Pi."), Some("Bad file.")), "Install Pi.");
    }

    #[test]
    fn dictation_shows_the_first_problem() {
        let mut voice = VoiceView {
            settings: Default::default(),
            warning: None,
            check: VoiceCheck::NotChecked,
            recorder: "arecord",
            recorder_unavailable: Some("Install arecord.".into()),
            microphone: VoiceCheck::Checking,
        };
        let issue = |voice: &VoiceView| dictation_health(voice).issue.unwrap_or_default();
        assert_eq!(issue(&voice), "Install arecord.");
        voice.recorder_unavailable = None;
        assert_eq!(issue(&voice), "Checking the default microphone...");
        voice.microphone = VoiceCheck::NotChecked;
        assert_eq!(issue(&voice), "Microphone not detected.");
        voice.microphone = VoiceCheck::Ready;
        assert_eq!(issue(&voice), "Speech-to-text endpoint not configured.");
        voice.check = VoiceCheck::Checking;
        assert_eq!(issue(&voice), "Checking speech-to-text...");
        voice.check = VoiceCheck::Ready;
        assert!(dictation_health(&voice).is_good());
    }
}
