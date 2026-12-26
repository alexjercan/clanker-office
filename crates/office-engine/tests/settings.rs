//! The settings of the app, with the fake harnesses.

mod common;

use std::fs;
use std::time::Duration;

use common::{World, resources, until};
use office_core::account::AccountState;
use office_core::api::SettingsApi;
use office_core::harness::Harness;
use office_core::models::Model;
use office_core::settings::{SOUNDS_FILE, VoiceSettings};
use office_engine::{IDLE_SLEEP, IDLE_SLEEP_VARIABLE, Settings, idle_sleep};

fn settings(world: &World) -> Settings {
    let runtime = world.runtime.handle().clone();
    Settings::start(
        world.folders(),
        resources(),
        world.environment.clone(),
        runtime,
    )
    .unwrap()
}

#[test]
fn the_accounts_of_all_harnesses_are_checked() {
    let world = World::new();
    world.set(Harness::Codex, "account", "out");
    world.uninstall(Harness::Agy);
    let settings = settings(&world);
    let probes = |harness| world.records(harness, "probes").len();
    assert_eq!(probes(Harness::Claude), 0, "no check without a request");
    settings.refresh_accounts();
    let accounts = until("all checks end", || {
        let accounts = settings.accounts();
        accounts
            .iter()
            .all(|view| !view.checking)
            .then_some(accounts)
    });
    for view in accounts {
        let expected = match view.harness {
            Harness::Codex => AccountState::SignedOut,
            Harness::Agy => AccountState::Unavailable,
            _ => AccountState::Connected,
        };
        assert_eq!(view.account.state, expected, "{:?}", view.harness);
        assert_eq!(view.unavailable.is_some(), view.harness == Harness::Agy);
    }
}

#[test]
fn models_and_voice_settings_stay_after_a_restart() {
    let world = World::new();
    let first = settings(&world);
    let model = Model {
        id: "my-model".into(),
        label: "Mine".into(),
    };
    first.add_model(Harness::Claude, model.clone()).unwrap();
    assert!(first.add_model(Harness::Claude, model.clone()).is_err());
    let default = first.models().models(Harness::Codex)[0].id.clone();
    first.remove_model(Harness::Codex, &default).unwrap();
    let voice = VoiceSettings {
        url: "http://127.0.0.1:9/v1".into(),
        ..first.voice().settings
    };
    first.save_voice(voice.clone()).unwrap();
    drop(first);
    let again = settings(&world);
    assert!(again.models().models(Harness::Claude).contains(&model));
    let codex = again.models();
    assert!(
        codex
            .models(Harness::Codex)
            .iter()
            .all(|model| model.id != default)
    );
    assert_eq!(again.voice().settings, voice);
    assert!(again.models_warning().is_none() && again.content_problem().is_none());
    assert_eq!(again.skills().len(), 5);
    assert!(!again.prompts().is_empty());
}

#[test]
fn the_sleep_time_of_the_environment_must_be_a_number() {
    let world = World::new();
    let mut environment = world.environment.clone();
    assert_eq!(idle_sleep(&environment), Ok(IDLE_SLEEP));
    assert_eq!(IDLE_SLEEP, Duration::from_secs(600));
    environment.set(IDLE_SLEEP_VARIABLE, "5");
    assert_eq!(idle_sleep(&environment), Ok(Duration::from_secs(5)));
    environment.set(IDLE_SLEEP_VARIABLE, "soon");
    assert!(
        idle_sleep(&environment)
            .unwrap_err()
            .contains(IDLE_SLEEP_VARIABLE)
    );
}

#[test]
fn a_damaged_setting_of_a_project_has_a_message() {
    let mut world = World::new();
    let floor = world.open();
    assert_eq!(floor.api.settings_problem(), None);
    let mut settings = floor.api.settings();
    settings.theme = Some("retro-90s".into());
    settings.sounds = false;
    floor.api.save_settings(settings);
    drop(floor);
    world.shutdown();
    let file = world.state(&world.project()).join(SOUNDS_FILE);
    fs::write(&file, "loud").unwrap();

    world.start();
    let floor = world.open();
    let problem = floor.api.settings_problem();
    assert_eq!(
        problem.as_deref(),
        Some("The saved sound setting is not on or off.")
    );
    // The other setting is still there. A new value repairs the file.
    let mut settings = floor.api.settings();
    assert_eq!(settings.theme.as_deref(), Some("retro-90s"));
    settings.sounds = false;
    floor.api.save_settings(settings);
    drop(floor);
    world.restart();
    let floor = world.open();
    assert_eq!(floor.api.settings_problem(), None);
    assert!(!floor.api.settings().sounds);
}
