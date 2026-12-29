//! A click on the things of the room that only play.

use office_app::assets::Sheet;
use office_app::ui::canvas::{Draw, Picture};
use office_sim::cues::Cue;
use office_sim::map::{Cupboard, Picture as WallPicture, PropKind};

use crate::desktop::{Desktop, FLOOR, alpha};

const MIDNIGHT: i64 = 0;
const KITCHEN: PropKind = PropKind::Kitchenette(Cupboard::Wall);
const PLANET: PropKind = PropKind::Picture(WallPicture::Planet);

fn room() -> Desktop {
    let mut desktop = Desktop::new(&[alpha()]);
    desktop.wait(3.0);
    desktop.cues.clear();
    desktop
}

impl Desktop {
    /// How often a sheet is on the canvas, with a strength of more than zero.
    fn count(&self, sheet: Sheet) -> usize {
        let commands = self.app.ui.canvas.commands.iter();
        let is_it = |command: &&Draw| {
            matches!(command, Draw::Image { picture: Picture::Sheet(found), tint, .. }
                if *found == sheet && tint.a > 0)
        };
        commands.filter(is_it).count()
    }

    fn click_prop(&mut self, kind: &PropKind) {
        let at = self.prop(kind);
        self.click_at(at);
    }
}

#[test]
fn each_thing_answers_a_click_with_its_sound() {
    for (kind, cue) in [
        (PropKind::WaterDispenser, Cue::WaterGlug),
        (PropKind::Fridge, Cue::FridgeDoor),
        (KITCHEN, Cue::CoffeePour),
        (PropKind::SnackMachine, Cue::SnackDrop),
        (PropKind::Bookshelf, Cue::BookSlide),
        (PropKind::Lamp, Cue::LampSwitch),
        (PropKind::Dartboard, Cue::DartHit),
        (PLANET, Cue::PictureTap),
    ] {
        let mut desktop = room();
        desktop.click_prop(&kind);
        assert!(!desktop.has_window(), "{kind:?}");
        let moves = !matches!(kind, PropKind::WaterDispenser | PropKind::Lamp);
        assert_eq!(desktop.app.is_moving(), moves, "{kind:?}");
        desktop.wait(3.0);
        assert_eq!(desktop.cues, [cue], "{kind:?}");
        assert!(!desktop.app.is_moving(), "{kind:?}");
    }
}

#[test]
fn the_things_are_quiet_without_sounds_and_below_the_pointer() {
    let mut desktop = room();
    let kinds = [PropKind::Fridge, PropKind::Dartboard, PLANET];
    for kind in &kinds {
        let at = desktop.prop(kind);
        desktop.point(at);
        desktop.wait(2.0);
    }
    assert_eq!(desktop.cues, []);
    desktop.settings.set_sounds(false);
    for kind in &kinds {
        desktop.click_prop(kind);
        assert!(desktop.app.is_moving(), "{kind:?}");
        desktop.wait(3.0);
    }
    assert_eq!(desktop.cues, []);
}

#[test]
fn a_lamp_gives_light_by_day_and_can_be_off_at_night() {
    let mut desktop = room();
    assert_eq!(desktop.count(Sheet::Light), 0);
    desktop.click_prop(&PropKind::Lamp);
    assert_eq!(desktop.count(Sheet::Light), 1);
    desktop.click_prop(&PropKind::Lamp);
    assert_eq!(desktop.count(Sheet::Light), 0);

    desktop.now = MIDNIGHT;
    desktop.frame();
    let all = desktop.count(Sheet::Light);
    assert!(all > 1);
    desktop.click_prop(&PropKind::Lamp);
    assert_eq!(desktop.count(Sheet::Light), all - 1);
}

#[test]
fn steam_and_darts_are_in_the_room() {
    let mut desktop = room();
    desktop.click_prop(&KITCHEN);
    assert_eq!(desktop.count(Sheet::Steam), 1);
    for _ in 0..2 {
        desktop.click_prop(&PropKind::Dartboard);
        desktop.wait(0.5);
    }
    assert_eq!(desktop.count(Sheet::Dart), 2);
    desktop.wait(2.0);
    assert_eq!(desktop.count(Sheet::Steam), 0);
    assert_eq!(desktop.count(Sheet::Dart), 2, "they stay in the board");
}

#[test]
fn a_click_that_closes_something_moves_nothing() {
    let mut desktop = room();
    desktop.click_worker(1);
    assert!(desktop.app.bubble().is_some());
    desktop.wait(1.0);
    desktop.cues.clear();
    // The bubble does not cover the dartboard.
    desktop.click_prop(&PropKind::Dartboard);
    assert!(desktop.app.bubble().is_none());
    desktop.wait(1.0);
    assert!(!desktop.cues.contains(&Cue::DartHit));
    assert_eq!(desktop.count(Sheet::Dart), 0);

    // A window is in front of the picture, so the picture does not see the pointer.
    desktop.point(FLOOR);
    desktop.open(&PropKind::Whiteboard);
    desktop.wait(3.0);
    let at = desktop.prop(&PLANET);
    desktop.point(at);
    let floor = desktop.app.active().unwrap();
    assert!(!desktop.app.sim(floor).unwrap().decor.is_moving());
}
