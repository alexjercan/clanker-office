//! The settings of the app, with the fake harnesses.

mod common;

use std::fs;
use std::path::Path;
use std::sync::mpsc;
use std::time::{Duration, Instant};

use common::{World, resources, until};
use office_core::account::AccountState;
use office_core::api::SettingsApi;
use office_core::harness::Harness;
use office_core::models::Model;
use office_core::settings::{
    LookSettings, REPORT_FLOOR_FILE, SOUNDS_FILE, THEME_FILE, VoiceSettings,
};
use office_core::state::StateFolder;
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
fn the_look_and_the_floor_for_reports_are_for_all_projects_and_stay_after_a_restart() {
    let mut world = World::new();
    let floor = world.open();
    // Files of a project have no effect.
    let project = floor.state_folder();
    fs::write(project.join(THEME_FILE), "phosphor-green").unwrap();
    fs::write(project.join(SOUNDS_FILE), "loud").unwrap();
    drop(floor);
    world.restart();
    let first = settings(&world);
    assert_eq!(first.look(), LookSettings::default());
    assert_eq!(first.look_problem(), None);

    let look = LookSettings {
        theme: Some("retro-90s".into()),
        sounds: false,
        report_floor: Some("/projects/office".into()),
    };
    first.save_theme("warm-amber");
    first.save_theme("retro-90s");
    first.save_sounds(false);
    first.save_report_floor(Path::new("/projects/office"));
    assert_eq!(first.look(), look, "the change is there at once");
    drop(first);
    let again = settings(&world);
    assert_eq!((again.look(), again.look_problem()), (look, None));
    let saved = |folder: &Path, name: &str| fs::read_to_string(folder.join(name)).unwrap();
    assert_eq!(saved(&world.folders().app(), THEME_FILE), "retro-90s");
    assert_eq!(
        saved(&world.folders().app(), REPORT_FLOOR_FILE),
        "/projects/office"
    );
    assert_eq!(saved(&project, THEME_FILE), "phosphor-green");
    assert_eq!(saved(&project, SOUNDS_FILE), "loud");
}

#[test]
fn a_damaged_sound_setting_has_a_message_until_its_next_change() {
    let world = World::new();
    let first = settings(&world);
    first.save_theme("retro-90s");
    first.save_sounds(false);
    drop(first);
    let file = world.folders().app().join(SOUNDS_FILE);
    fs::write(&file, "loud").unwrap();

    let damaged = settings(&world);
    let problem = Some("The saved sound setting is not on or off.");
    assert_eq!(damaged.look_problem().as_deref(), problem);
    // The other setting is still there. A new value repairs the file.
    assert_eq!(damaged.look().theme.as_deref(), Some("retro-90s"));
    // Another theme does not repair it, also not after its save.
    damaged.save_theme("warm-amber");
    assert_eq!(damaged.look_problem().as_deref(), problem);
    let theme = world.folders().app().join(THEME_FILE);
    until("the theme is on the disk", || {
        (fs::read_to_string(&theme).unwrap() == "warm-amber").then_some(())
    });
    assert_eq!(damaged.look_problem().as_deref(), problem);
    drop(damaged);
    let damaged = settings(&world);
    assert_eq!(damaged.look_problem().as_deref(), problem);
    damaged.save_sounds(false);
    until("the sound setting is on the disk", || {
        damaged.look_problem().is_none().then_some(())
    });
    drop(damaged);
    let again = settings(&world);
    assert_eq!(again.look_problem(), None);
    assert!(!again.look().sounds);
}

#[test]
fn a_look_that_is_not_on_the_disk_has_a_message() {
    let world = World::new();
    let settings = settings(&world);
    // A folder at the place of the file stops the save.
    let file = world.folders().app().join(THEME_FILE);
    fs::create_dir(&file).unwrap();
    settings.save_theme("retro-90s");
    let problem = until("the save fails", || settings.look_problem());
    assert!(
        problem.starts_with("Could not save the theme. "),
        "{problem}"
    );
    assert_eq!(settings.look().theme.as_deref(), Some("retro-90s"));
    // The sounds do not hide it.
    settings.save_sounds(false);
    let sounds = world.folders().app().join(SOUNDS_FILE);
    until("the sound setting is on the disk", || {
        sounds.is_file().then_some(())
    });
    assert_eq!(settings.look_problem(), Some(problem));
    fs::remove_dir(&file).unwrap();
    settings.save_theme("warm-amber");
    until("the theme is on the disk", || {
        settings.look_problem().is_none().then_some(())
    });
    assert!(file.is_file());
}

#[test]
fn another_app_with_the_lock_stops_neither_the_start_nor_the_end() {
    const HOLD: Duration = Duration::from_secs(20);
    let world = World::new();
    let first = settings(&world);
    first.save_theme("retro-90s");
    drop(first);
    let folder = StateFolder::create(world.folders().app()).unwrap();
    let held = folder.try_lock("look.lock").unwrap().unwrap();
    // Without a limit, the test fails after this time and does not hang.
    let (release, released) = mpsc::channel::<()>();
    let holder = std::thread::spawn(move || {
        let _ = released.recv_timeout(HOLD);
        drop(held);
    });

    let start = Instant::now();
    let locked = settings(&world);
    assert_eq!(locked.look().theme.as_deref(), Some("retro-90s"));
    assert_eq!(locked.look_problem(), None);
    locked.save_theme("warm-amber");
    let problem = until("the save fails", || locked.look_problem());
    assert!(
        problem.starts_with("Could not save the theme. ") && problem.contains("look.lock"),
        "{problem}"
    );
    locked.save_theme("phosphor-green");
    locked.save_sounds(false);
    drop(locked);
    assert!(start.elapsed() < HOLD, "{:?}", start.elapsed());
    release.send(()).unwrap();
    holder.join().unwrap();
    assert_eq!(settings(&world).look().theme.as_deref(), Some("retro-90s"));
}
