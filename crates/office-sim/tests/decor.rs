//! The things of the room that move or shine after a click.

mod common;

use common::floor;
use office_sim::cues::Cue;
use office_sim::decor::{Decor, FRIDGE_OPEN};
use office_sim::map::{Picture, Prop, PropKind, RoomMap};

const FRAME: f32 = 1.0 / 60.0;
const ON: u8 = u8::MAX;

fn all(is_it: impl Fn(&PropKind) -> bool) -> Vec<Prop> {
    let map = RoomMap::office(floor(1), &[]);
    let props = map.props().iter().filter(|prop| is_it(&prop.kind));
    props.cloned().collect()
}

fn one(is_it: impl Fn(&PropKind) -> bool) -> Prop {
    all(is_it).remove(0)
}

/// Let time pass until nothing moves, and look at each frame.
fn finish(decor: &mut Decor, mut look: impl FnMut(&Decor)) {
    for _ in 0..600 {
        if !decor.is_moving() {
            return;
        }
        look(decor);
        decor.update(FRAME);
    }
    panic!("it moves for 10 seconds");
}

#[test]
fn a_thing_moves_once_and_rests_again() {
    for (kind, cue, wanted) in [
        (PropKind::Fridge, Cue::FridgeDoor, vec![1, FRIDGE_OPEN, 1]),
        (PropKind::SnackMachine, Cue::SnackDrop, vec![1, 0, 1, 2, 3]),
        (PropKind::Bookshelf, Cue::BookSlide, vec![1, 2, 1]),
    ] {
        let prop = one(|other| *other == kind);
        let mut decor = Decor::default();
        assert_eq!(decor.frame(&prop), 0);
        assert_eq!(decor.click(&prop, 0), Some(cue));
        assert_eq!(decor.click(&prop, 0), None, "{kind:?} finishes first");
        let mut frames = Vec::new();
        finish(&mut decor, |decor| frames.push(decor.frame(&prop)));
        frames.dedup();
        assert_eq!(frames, wanted, "{kind:?}");
        assert_eq!(decor.frame(&prop), 0);
        assert_eq!(decor.click(&prop, 0), Some(cue));
    }
}

#[test]
fn the_coffee_machine_steams_for_a_moment() {
    let kitchen = one(|kind| matches!(kind, PropKind::Kitchenette(_)));
    let mut decor = Decor::default();
    assert_eq!(decor.steam(&kitchen), None);
    assert_eq!(decor.click(&kitchen, 0), Some(Cue::CoffeePour));
    let mut frames = Vec::new();
    finish(&mut decor, |decor| frames.extend(decor.steam(&kitchen)));
    frames.dedup();
    assert!(frames.starts_with(&[0, 1, 2, 3, 0]), "{frames:?}");
    assert_eq!(decor.steam(&kitchen), None);
}

#[test]
fn a_picture_sways_less_below_the_pointer_than_after_a_click() {
    let pictures = all(|kind| matches!(kind, PropKind::Picture(_)));
    let [planet, cat] = &pictures[..] else {
        panic!("{pictures:?}");
    };
    assert_eq!(planet.kind, PropKind::Picture(Picture::Planet));
    let widest = |decor: &mut Decor| {
        let mut widest: f32 = 0.0;
        finish(decor, |decor| {
            widest = widest.max(decor.tilt(planet).abs());
            assert_eq!(decor.tilt(cat), 0.0);
        });
        widest
    };
    let mut decor = Decor::default();
    decor.hover(Some(planet));
    let hover = widest(&mut decor);
    assert!(hover > 0.5, "{hover}");
    // It moves only when the pointer comes.
    decor.hover(Some(planet));
    assert!(!decor.is_moving());
    decor.hover(None);
    assert!(!decor.is_moving());
    decor.hover(Some(planet));
    assert!(decor.is_moving());

    // The click does not wait for the end of that.
    assert_eq!(decor.click(planet, 0), Some(Cue::PictureTap));
    let click = widest(&mut decor);
    assert!(click > 1.5 * hover, "{click} {hover}");
    assert_eq!(decor.tilt(planet), 0.0);
}

#[test]
fn only_pictures_move_below_the_pointer() {
    let mut decor = Decor::default();
    for prop in all(|kind| !matches!(kind, PropKind::Picture(_))) {
        decor.hover(Some(&prop));
        assert!(!decor.is_moving(), "{:?}", prop.kind);
    }
}

#[test]
fn a_lamp_has_its_own_switch_until_the_day_agrees() {
    let lamps = all(|kind| *kind == PropKind::Lamp);
    let [first, second] = &lamps[..] else {
        panic!("{lamps:?}");
    };
    let mut decor = Decor::default();
    // At noon.
    assert_eq!(decor.lamp(first, 0), 0);
    assert_eq!(decor.click(first, 0), Some(Cue::LampSwitch));
    decor.follow_day(0);
    assert_eq!((decor.lamp(first, 0), decor.lamp(second, 0)), (ON, 0));
    assert!(!decor.is_moving(), "a lamp that is on needs no fast frames");
    // The evening comes, and the night. Then the lamp follows the day again.
    decor.follow_day(100);
    assert_eq!((decor.lamp(first, 100), decor.lamp(second, 100)), (ON, 100));
    decor.follow_day(ON);
    assert_eq!((decor.lamp(first, ON), decor.lamp(first, 0)), (ON, 0));

    // Off at night, and on again with a second click.
    decor.click(second, ON);
    decor.follow_day(ON);
    assert_eq!((decor.lamp(first, ON), decor.lamp(second, ON)), (ON, 0));
    decor.click(second, ON);
    assert_eq!(decor.lamp(second, ON), ON);
}

#[test]
fn three_darts_stay_in_the_board() {
    let board = one(|kind| *kind == PropKind::Dartboard);
    let (width, height) = (board.sprite.width, board.sprite.height);
    let mut decor = Decor::default();
    assert_eq!(decor.darts().count(), 0);
    for (hits, wanted) in [1, 2, 3, 1, 2, 3, 1, 2].into_iter().enumerate() {
        assert_eq!(decor.click(&board, 0), None, "the sound comes with the hit");
        assert_eq!(decor.click(&board, 0), None);
        assert_eq!(decor.hits(), hits, "it flies");
        assert_eq!(decor.darts().filter(|dart| dart.flies).count(), 1);
        finish(&mut decor, |_| ());
        assert_eq!(decor.hits(), hits + 1, "one dart for two fast clicks");
        let darts: Vec<_> = decor.darts().collect();
        assert_eq!(darts.len(), wanted);
        for dart in darts {
            assert!(!dart.flies);
            assert!((0..width).contains(&dart.x) && (0..height).contains(&dart.y));
        }
    }
}
