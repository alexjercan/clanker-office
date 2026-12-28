//! The clock on the wall: themes, sounds, accounts, dictation and models.

use office_app::input::Key;
use office_app::ui::canvas::Point;
use office_core::account::{Account, AccountState, AccountView, Quota};
use office_core::api::{SettingsApi, VoiceCheck};
use office_core::harness::Harness;
use office_core::models::Model;
use office_core::settings::VoiceSettings;
use office_sim::map::PropKind;

use crate::common::{FakeSettings, SettingsCall};
use crate::desktop::{Desktop, FLOOR, PROJECT, alpha, floor};

const CLOCK: PropKind = PropKind::Clock;
const FIVE_HOURS: u64 = 5 * 3600;
const WEEK: u64 = 7 * 24 * 3600;
const THEMES: [(&str, &str); 3] = [
    ("Phosphor Green CRT", "phosphor-green"),
    ("90s Cozy Pixel OS", "retro-90s"),
    ("Warm Amber CRT", "warm-amber"),
];

fn theme(desktop: &Desktop) -> Option<String> {
    desktop.settings.look().theme
}

fn account(harness: Harness, state: AccountState, quotas: Vec<Quota>) -> AccountView {
    AccountView {
        harness,
        account: Account { state, quotas },
        checking: false,
        unavailable: None,
    }
}

fn quota(percent_used: f64, period: Option<u64>, reset_at: Option<i64>) -> Quota {
    Quota {
        percent_used,
        period_seconds: period,
        reset_at,
        label: None,
    }
}

impl Desktop {
    fn open_page(&mut self, page: &str) {
        self.open(&CLOCK);
        self.press("Tab", page);
    }

    fn close_clock(&mut self) {
        self.key(Key::KEY_ESCAPE);
        assert!(self.app.clock().is_none());
    }
}

#[test]
fn a_theme_changes_the_window_at_once() {
    let mut desktop = Desktop::new(&[alpha()]);
    desktop.point(desktop.prop(&CLOCK));
    desktop.sees(&["Clock", "settings"]);
    desktop.open(&CLOCK);
    assert_eq!(
        desktop.items("Theme"),
        ["Phosphor Green CRT", "90s Cozy Pixel OS", "Warm Amber CRT"]
    );
    let mut colors = Vec::new();
    for (name, id) in THEMES {
        desktop.press("Theme", name);
        assert_eq!(theme(&desktop).as_deref(), Some(id));
        assert!(desktop.app.clock().is_some());
        let theme = &desktop.app.ui.theme;
        colors.push((theme.casing_light, theme.screen, theme.text));
    }
    assert!(colors[0] != colors[1] && colors[1] != colors[2] && colors[0] != colors[2]);

    // The keys choose too. They stop at both ends of the list.
    for (key, id) in [
        (Key::KEY_DOWN, "warm-amber"),
        (Key::KEY_UP, "retro-90s"),
        (Key::KEY_UP, "phosphor-green"),
        (Key::KEY_UP, "phosphor-green"),
    ] {
        desktop.key(key);
        assert_eq!(theme(&desktop).as_deref(), Some(id));
    }
    desktop.press("X", "");
    assert!(desktop.app.clock().is_none());
    // The other windows have the same colors.
    let screen = desktop.app.ui.theme.screen;
    desktop.open(&PropKind::Whiteboard);
    assert_eq!(desktop.app.ui.theme.screen, screen);
}

#[test]
fn the_sounds_have_a_switch() {
    let mut desktop = Desktop::new(&[alpha()]);
    desktop.open(&CLOCK);
    desktop.sees(&["Audio Settings", "On"]);
    for sounds in [false, true, false] {
        desktop.press("Sounds", "");
        assert_eq!(desktop.settings.look().sounds, sounds);
        desktop.sees(&[if sounds { "On" } else { "Off" }]);
    }
    assert_eq!(theme(&desktop), None, "the theme does not change");
}

#[test]
fn a_bad_saved_setting_opens_the_clock() {
    let settings = FakeSettings::new();
    settings.set_theme("gone");
    let mut desktop = Desktop::with(&[alpha()], settings);
    let missing = "The theme gone does not exist. Select another one.";
    assert!(desktop.app.clock().is_some());
    desktop.sees(&[missing]);
    desktop.press("Theme", "Phosphor Green CRT");
    assert!(!desktop.shows(missing));
    desktop.close_clock();
    desktop.wait(1.0);
    assert!(desktop.app.clock().is_none(), "the error shows only once");

    let settings = FakeSettings::new();
    let damaged = "The saved sound setting is not on or off.";
    settings.set_sounds_problem(damaged);
    let mut desktop = Desktop::with(&[alpha()], settings);
    desktop.sees(&[damaged]);
    desktop.press("Theme", "90s Cozy Pixel OS");
    desktop.sees(&[damaged]);
    desktop.press("Sounds", "");
    assert!(!desktop.shows(damaged));
}

#[test]
fn a_click_outside_opens_nothing_behind() {
    let mut desktop = Desktop::new(&[alpha()]);
    let desk = Point::new(80.0, 145.0);
    desktop.open(&CLOCK);
    desktop.click_at(desk);
    assert!(desktop.app.clock().is_none() && desktop.app.computer().is_none());
    desktop.click_at(desk);
    assert!(desktop.app.computer().is_some());
    desktop.click_at(Point::new(432.0, 3.0));
    assert!(desktop.app.clock().is_none() && desktop.app.computer().is_none());
    desktop.open(&CLOCK);
    desktop.click_at(desktop.prop(&PropKind::Whiteboard));
    desktop.click_at(FLOOR);
    assert!(!desktop.has_window());
}

#[test]
fn accounts_and_microphone_are_checked_at_the_first_visit() {
    let mut desktop = Desktop::new(&[alpha()]);
    desktop.open(&CLOCK);
    assert_eq!(
        desktop.settings.take_calls(),
        [SettingsCall::RefreshContent]
    );
    desktop.press("Tab", "Models");
    desktop.press("Tab", "Office");
    assert_eq!(desktop.settings.take_calls(), []);
    desktop.press("Tab", "Accounts");
    let accounts = [SettingsCall::RefreshContent, SettingsCall::RefreshAccounts];
    assert_eq!(desktop.settings.take_calls(), accounts);
    desktop.press("Tab", "Dictation");
    assert_eq!(
        desktop.settings.take_calls(),
        [SettingsCall::CheckMicrophone]
    );
    desktop.press("Tab", "Accounts");
    desktop.press("Tab", "Dictation");
    assert_eq!(desktop.settings.take_calls(), []);
    desktop.press("Tab", "Accounts");
    desktop.press("Refresh", "");
    assert_eq!(desktop.settings.take_calls(), accounts);
    // The next window checks again.
    desktop.close_clock();
    desktop.open_page("Accounts");
    assert_eq!(desktop.settings.take_calls().len(), 3);
}

#[test]
fn an_account_shows_its_limits_or_its_problem() {
    use AccountState::{Checking, Connected, SignedOut, Unavailable};
    let mut desktop = Desktop::new(&[alpha()]);
    let now = desktop.now;
    let hours = quota(25.0, Some(FIVE_HOURS), Some(now + 9000));
    let week = quota(52.5, Some(WEEK), None);
    let missing = "CLANKER_CODEX_ENTRY must point to an executable Codex CLI.";
    let mut offline = account(Harness::Copilot, Unavailable, Vec::new());
    offline.unavailable = Some(missing.into());
    let mut late = account(Harness::Agy, Connected, Vec::new());
    late.checking = true;
    desktop.settings.set_accounts(vec![
        account(Harness::Codex, Connected, vec![hours, week]),
        account(Harness::Claude, SignedOut, Vec::new()),
        late,
        account(Harness::Pi, Checking, Vec::new()),
        offline,
    ]);
    desktop.open_page("Accounts");
    desktop.size = (960, 760);
    desktop.frame();
    desktop.sees(&[
        "Signed in",
        "25%",
        "52% used",
        "Signed out",
        "Limits unavailable.",
        "Checking usage limits...",
        "Checking sign-in...",
        missing,
    ]);
    desktop.settings.set_accounts(vec![
        account(Harness::Codex, Connected, Vec::new()),
        account(Harness::Claude, Unavailable, Vec::new()),
        account(Harness::Pi, Connected, Vec::new()),
    ]);
    desktop.frame();
    desktop.sees(&[
        "No usage limits reported.",
        "Account check failed.",
        "Ready",
    ]);
}

#[test]
fn the_speech_service_is_checked_before_it_is_saved() {
    let mut desktop = Desktop::new(&[alpha()]);
    desktop.open_page("Dictation");
    desktop.sees(&["test available", "Input detected"]);
    desktop.settings.take_calls();
    desktop.fill("Endpoint URL", "file:///tmp/voice");
    desktop.press("Save", "");
    desktop.sees(&["Enter an HTTP or HTTPS endpoint URL without credentials."]);
    desktop.fill("Endpoint URL", "http://127.0.0.1:1/inference");
    desktop.fill("Model", "office-speech");
    desktop.fill("API key variable", "9INVALID");
    desktop.press("Save", "");
    desktop.sees(&["Enter an environment variable name for the API key."]);
    assert_eq!(desktop.settings.take_calls(), []);
    desktop.fill("API key variable", "OFFICE_TEST_KEY");
    desktop.press("Save", "");
    desktop.sees(&["Saved."]);
    let saved = VoiceSettings {
        url: "http://127.0.0.1:1/inference".into(),
        model: "office-speech".into(),
        key_env: "OFFICE_TEST_KEY".into(),
    };
    assert_eq!(
        desktop.settings.take_calls(),
        [
            SettingsCall::SaveVoice(saved.clone()),
            SettingsCall::CheckVoice(saved),
            SettingsCall::CheckMicrophone,
        ]
    );

    let refused = "The service refused the key.";
    desktop.settings.change_voice(|voice| {
        voice.check = VoiceCheck::Failed(refused.into());
        voice.microphone = VoiceCheck::Failed("No input device.".into());
        voice.recorder_unavailable = Some("Install a recorder.".into());
    });
    desktop.frame();
    desktop.sees(&[refused, "No input device.", "Install a recorder."]);
}

#[test]
fn a_new_model_is_in_the_form_for_a_new_agent() {
    let mut desktop = Desktop::new(&[floor(1, PROJECT, &[])]);
    desktop.open_page("Models");
    desktop.size = (960, 760);
    desktop.frame();
    desktop.press("Harness", "");
    desktop.press("Pi", "");
    desktop.fill("Model ID", "no-provider");
    desktop.press("Add model", "");
    desktop.sees(&["Enter a Pi model ID in provider/model format."]);
    desktop.press("Harness", "");
    desktop.press("Codex", "");
    let label = desktop.control("Display name", "").unwrap();
    assert!(label.x < desktop.control("Model ID", "").unwrap().x);
    desktop.fill("Display name", "Office Test");
    desktop.fill("Model ID", "test-office-model");
    desktop.press("Add model", "");
    desktop.sees(&["Model added.", "Office Test", "test-office-model"]);
    desktop.press("Add model", "");
    assert!(!desktop.shows("Model added."), "the form is empty again");
    desktop.size = (960, 512);
    desktop.frame();
    desktop.close_clock();

    desktop.key(Key::KEY_ONE);
    desktop.press("Harness", "");
    let codex = desktop.items("Choice");
    let codex = codex.iter().find(|item| item.contains("Codex")).unwrap();
    let codex = codex.to_string();
    desktop.press("Choice", &codex);
    desktop.press("Model", "");
    assert!(desktop.items("Choice").contains(&"Office Test"));
    desktop.key(Key::KEY_ESCAPE);
    desktop.key(Key::KEY_ESCAPE);

    desktop.open_page("Models");
    desktop.press("Remove", "test-office-model");
    desktop.sees(&["Model removed."]);
    assert!(!desktop.shows("test-office-model"));
}

#[test]
fn a_model_of_pi_changes_its_account() {
    let mut desktop = Desktop::new(&[alpha()]);
    let model = Model {
        id: "test/one".into(),
        label: String::new(),
    };
    desktop.open_page("Accounts");
    desktop.press("Tab", "Models");
    desktop.settings.take_calls();
    desktop.press("Harness", "");
    desktop.press("Pi", "");
    desktop.fill("Model ID", &model.id);
    desktop.press("Add model", "");
    assert_eq!(
        desktop.settings.take_calls(),
        [SettingsCall::RefreshAccounts]
    );
}
