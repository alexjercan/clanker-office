//! The sounds in the window of the printer. No test needs an audio device.

use office_app::input::Key;
use office_app::sound::{Heard, Track};
use office_app::ui::canvas::Point;
use office_core::api::FloorApi;
use office_sim::map::PropKind;

use crate::common::wav;
use crate::desktop::{Desktop, FLOOR, PROJECT, floor};
use crate::printer::Files;

const LONG: &str = "long.wav";
const SHORT: &str = "short.wav";
const LENGTH: f32 = 20.0;

/// The long sound is the first file.
fn sounds() -> Files {
    let files = Files::new();
    files.present(1, SHORT, wav(44_100, 1, 0.5, |_| 0.5), 1);
    files.present(1, LONG, wav(8000, 2, LENGTH, |_| 0.5), 2);
    files
}

impl Desktop {
    fn track(&self) -> Option<&Track> {
        self.app.ui.listens.as_ref()
    }

    /// The player reports its place, or its end.
    fn hear(&mut self, at: Option<f32>) {
        let number = self.track().unwrap().start.number;
        self.app.ui.heard = Some(Heard { number, at });
        self.frame();
    }

    /// A place on the wave, from 0 to 1.
    fn wave(&self, part: f32) -> Point {
        let area = self.control("Wave", "").unwrap();
        Point::new(area.x + part * area.width, area.center().y)
    }

    fn seeks(&self, seconds: f32) {
        let at = self.track().unwrap().start.at;
        assert!((at - seconds).abs() < 0.1, "{at}, not {seconds}");
    }
}

fn playing(files: &Files) -> Desktop {
    let mut desktop = files.desktop();
    desktop.open_printer();
    assert_eq!(desktop.track(), None);
    desktop.press("Play", "");
    assert!(desktop.track().unwrap().plays);
    desktop
}

#[test]
fn a_sound_shows_its_facts_and_plays_until_its_end() {
    let files = sounds();
    let mut desktop = playing(&files);
    desktop.sees(&["625 KB, 0:20, 8 kHz, stereo", "0:00 / 0:20", "Pause"]);
    let path = files.floor.view().printer.newest()[0].path.clone();
    assert_eq!(desktop.track().unwrap().path, path);
    desktop.hear(Some(7.9));
    desktop.sees(&["0:07 / 0:20"]);

    let start = desktop.track().unwrap().start;
    desktop.press("Pause", "");
    assert!(!desktop.track().unwrap().plays);
    desktop.sees(&["0:07 / 0:20", "Play"]);
    desktop.press("Play", "");
    // It goes on, and does not start again.
    assert_eq!(desktop.track().unwrap().start, start);

    desktop.hear(None);
    assert_eq!(desktop.track(), None);
    desktop.sees(&["0:00 / 0:20", "Play"]);
    // The old end does not stop the next start.
    desktop.press("Play", "");
    assert!(desktop.track().unwrap().plays);

    desktop.show_file(SHORT);
    desktop.sees(&["43 KB, 0.50 s, 44.1 kHz, mono", "0.00 / 0.50"]);
}

#[test]
fn a_click_on_the_wave_goes_to_this_place() {
    let files = sounds();
    let mut desktop = files.desktop();
    desktop.open_printer();
    // Without a sound only the start moves.
    desktop.click_at(desktop.wave(0.5));
    assert_eq!(desktop.track(), None);
    desktop.sees(&["0:10 / 0:20", "Play"]);
    desktop.press("Play", "");
    desktop.seeks(LENGTH / 2.0);

    let first = desktop.track().unwrap().start;
    desktop.hold(desktop.wave(0.25));
    desktop.sees(&["0:05 / 0:20"]);
    desktop.hear(Some(11.0));
    desktop.drag_to(desktop.wave(0.775));
    // The sound goes on at its place until the button is up.
    assert_eq!(desktop.track().unwrap().start, first);
    desktop.sees(&["0:15 / 0:20"]);
    desktop.point(FLOOR);
    desktop.seeks(0.775 * LENGTH);
    // A late report of the first start does not move the place.
    desktop.app.ui.heard = Some(Heard {
        number: first.number,
        at: Some(11.0),
    });
    desktop.frame();
    desktop.sees(&["0:15 / 0:20", "Pause"]);

    desktop.press("Pause", "");
    desktop.click_at(desktop.wave(0.125));
    assert!(!desktop.track().unwrap().plays);
    desktop.seeks(LENGTH / 8.0);
}

#[test]
fn a_sound_stops_when_the_user_leaves_it() {
    let files = sounds();
    let is_silent = |desktop: &mut Desktop| {
        assert_eq!(desktop.track(), None);
        desktop.open_printer();
        assert_eq!(desktop.track(), None);
        desktop.sees(&["Play", "0:00 / 0:20"]);
    };

    let mut desktop = playing(&files);
    desktop.show_file(SHORT);
    assert_eq!(desktop.track(), None);
    desktop.show_file(LONG);
    assert_eq!(desktop.track(), None);

    desktop.press("Play", "");
    desktop.key(Key::KEY_ESCAPE);
    is_silent(&mut desktop);

    let newest = files.floor.view().printer.newest()[0].file.id;
    files.ticket("Too loud", &[newest]);
    desktop.press("Play", "");
    desktop.press("Used in", "#1");
    assert_eq!(desktop.track(), None);
    desktop.press("< Printer", "");
    desktop.settle();
    assert_eq!(desktop.track(), None);
    desktop.sees(&["Play", "0:00 / 0:20"]);
}

#[test]
fn a_sound_stops_on_another_floor() {
    let files = sounds();
    let other = floor(2, "/projects/beta", &[]);
    let mut desktop = Desktop::new(&[files.floor.clone(), other]);
    let first = desktop.app.active().unwrap();
    desktop.open_printer();
    desktop.press("Play", "");
    desktop.app.open(std::path::Path::new("/projects/beta"));
    desktop.frame();
    assert_ne!(desktop.app.active(), Some(first));
    assert_eq!(desktop.track(), None);
    desktop.app.open(std::path::Path::new(PROJECT));
    desktop.frame();
    desktop.open(&PropKind::Printer);
    desktop.settle();
    assert_eq!(desktop.track(), None);
    desktop.sees(&["Play"]);
}

#[test]
fn the_switch_for_sounds_does_not_stop_a_file() {
    let files = sounds();
    let mut desktop = playing(&files);
    desktop.settings.set_sounds(false);
    desktop.cues.clear();
    desktop.settle();
    assert!(desktop.track().unwrap().plays);
    assert!(desktop.cues.is_empty());
}
