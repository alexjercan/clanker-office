//! The scenes of the clock settings.

use office_core::account::{Account, AccountState, AccountView, MONTHLY_ALLOWANCE, Quota};
use office_core::agent::AwayReason;
use office_core::api::VoiceCheck;
use office_core::harness::Harness;
use office_core::machine::Facing::Right;
use office_core::settings::VoiceSettings;

use crate::computer::themes;
use crate::scenes::{Scene, Stage, Stand, Step, lounge, scene, walk};

/// December 25 of 2026.
const DAY: i64 = 20_812;
const CLOCK: (f32, f32) = (432.0, 16.0);
const TAB: &str = "Tab";
const THEME: &str = "Theme";
const THEMES: [&str; 3] = ["Warm Amber CRT", "Phosphor Green CRT", "90s Cozy Pixel OS"];
const FIVE_HOURS: u64 = 5 * 3600;
const WEEK: u64 = 7 * 24 * 3600;
const MONTH: u64 = 30 * 24 * 3600;
/// The time zone of the pictures is one of eastern Europe.
const YEAR_2096: i64 = 4_000_010_800;
const DECEMBER_16: i64 = 1_797_447_600;
const YEAR_2028: i64 = 1_835_488_800;
const YEAR_2099: i64 = 4_070_916_000;

const fn quota(percent_used: f64, period: u64, reset_at: Option<i64>) -> Quota {
    Quota {
        percent_used,
        period_seconds: Some(period),
        reset_at,
        label: None,
    }
}

fn account(harness: Harness, state: AccountState, quotas: Vec<Quota>) -> AccountView {
    AccountView {
        harness,
        account: Account { state, quotas },
        checking: false,
        unavailable: None,
    }
}

fn copilot() -> AccountView {
    let allowance = Quota {
        label: Some(MONTHLY_ALLOWANCE),
        ..quota(27.5, MONTH, Some(YEAR_2099))
    };
    account(Harness::Copilot, AccountState::Connected, vec![allowance])
}

fn open_clock(stage: &mut Stage) {
    stage.day = DAY;
    (stage.hour, stage.minute) = (12, 0);
    stage.open_prop(CLOCK);
}

/// The user made the window 760 pixels high. The C host has a bar of 28 pixels.
fn open_tall(stage: &mut Stage) {
    open_clock(stage);
    stage.steps.push(Step::Resize(960, 732));
}

fn small(stage: &mut Stage) {
    stage.floor.set_sounds(true);
    stage.hire(2, "An agent with a very long name", 2);
    stage.hire(3, "Ada", 7);
}

fn office_small(stage: &mut Stage) {
    small(stage);
    open_clock(stage);
    stage.stands = Some(stage.by_theme([LOUNGE, HIDDEN, LOUNGE]));
    let theme = stage.by_theme(THEMES);
    stage.hover(THEME, theme);
}

fn office(stage: &mut Stage) {
    stage.floor.set_sounds(true);
    open_tall(stage);
    let theme = stage.by_theme(THEMES);
    stage.hover(THEME, theme);
}

fn sounds_off(stage: &mut Stage) {
    open_clock(stage);
}

fn sounds_error(stage: &mut Stage) {
    small(stage);
    stage.floor.set_theme("phosphor-green");
    let problem = "The saved sound setting is not on or off.";
    stage.floor.set_settings_problem(problem);
    stage.is_window = true;
}

fn theme_missing(stage: &mut Stage) {
    small(stage);
    stage.floor.set_sounds(false);
    stage.floor.set_theme("gone");
    let problem = "The theme gone does not exist. Select another one.";
    stage.floor.set_settings_problem(problem);
    stage.is_window = true;
}

fn browser_issue(stage: &mut Stage) {
    stage.hire(1, "Ada", 1);
    stage.floor.set_sounds(true);
    let issue = "Another app has browser review.";
    stage
        .floor
        .change(|view| view.browser_issue = Some(issue.into()));
    open_clock(stage);
}

fn accounts(stage: &mut Stage) {
    use AccountState::Connected;
    open_tall(stage);
    let weekly = |percent, reset| quota(percent, WEEK, Some(reset));
    let hours = |percent, reset| quota(percent, FIVE_HOURS, reset);
    // The window of Codex is half over.
    stage.minute = 6;
    let codex = vec![
        hours(25.0, Some(stage.now() + 9000)),
        weekly(52.5, YEAR_2096),
    ];
    let claude = vec![hours(23.0, Some(DECEMBER_16)), weekly(62.5, YEAR_2028)];
    let agy = vec![hours(25.0, None), weekly(87.5, YEAR_2028)];
    stage.settings.set_accounts(vec![
        account(Harness::Codex, Connected, codex),
        account(Harness::Claude, Connected, claude),
        account(Harness::Agy, Connected, agy),
        account(Harness::Pi, Connected, Vec::new()),
        copilot(),
    ]);
    stage.choose(TAB, "Accounts");
}

fn accounts_failed(stage: &mut Stage) {
    use AccountState::{Connected, SignedOut, Unavailable};
    open_clock(stage);
    let problem = "CLANKER_CODEX_ENTRY must point to an executable Codex CLI.";
    let codex = AccountView {
        unavailable: Some(problem.into()),
        ..account(Harness::Codex, Unavailable, Vec::new())
    };
    stage.settings.set_accounts(vec![
        codex,
        account(Harness::Claude, Connected, Vec::new()),
        account(Harness::Agy, SignedOut, Vec::new()),
        account(Harness::Pi, Connected, Vec::new()),
        copilot(),
    ]);
    stage.choose(TAB, "Accounts");
    stage.press("Refresh");
}

fn dictation(stage: &mut Stage) {
    stage
        .settings
        .change_voice(|voice| voice.recorder = "PipeWire");
    open_tall(stage);
    stage.choose(TAB, "Dictation");
}

fn no_microphone(stage: &mut Stage) {
    stage.hire(1, "Model check", 1);
    stage.away(1, AwayReason::Exited, "CLI exited");
    stage.settings.change_voice(|voice| {
        voice.recorder = "PipeWire";
        voice.settings = VoiceSettings {
            url: "http://127.0.0.1:37921/inference".into(),
            model: "office-speech".into(),
            key_env: "OFFICE_TEST_KEY".into(),
        };
        let problem = "Microphone not detected. Check the default audio input.";
        voice.microphone = VoiceCheck::Failed(problem.into());
    });
    open_clock(stage);
    stage.choose(TAB, "Dictation");
}

fn models(stage: &mut Stage) {
    open_tall(stage);
    stage.choose(TAB, "Models");
}

const LOUNGE: &[Stand] = &[lounge(2), lounge(3)];
/// Behind the window.
const HIDDEN: &[Stand] = &[walk(2, 512, 256, Right), walk(3, 544, 256, Right)];

pub const SETTINGS_SCENES: &[Scene] = themes! {
    "settings-accounts", accounts, &[];
    "settings-dictation", dictation, &[];
    "settings-models", models, &[];
    "settings-office", office, &[];
    "settings-office-small", office_small, LOUNGE;
    "settings-sounds-off", sounds_off, &[];
};

pub const SETTINGS_ERRORS: &[Scene] = &[
    scene("settings-accounts-failed", 0.0, accounts_failed, &[]),
    scene("settings-browser-issue", 0.0, browser_issue, &[lounge(1)]),
    scene("settings-dictation-no-microphone", 0.0, no_microphone, &[]),
    scene("settings-sounds-error", 0.0, sounds_error, LOUNGE),
    scene("settings-theme-missing", 0.0, theme_missing, LOUNGE),
];
