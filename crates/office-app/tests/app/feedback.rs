//! The bug report of F10, with the picture that the window gives.

use office_app::input::{Event, Key, Modifiers};
use office_app::ui::canvas::Rect;
use office_core::api::{FloorApi, SettingsApi};
use office_sim::map::PropKind;

use crate::common::{FakeFloor, SettingsCall};
use crate::desktop::{Desktop, FLOOR, FRAME, PROJECT, alpha, floor};
use crate::printer::{Files, TO_PRINTER, VIEW_IMAGE};
use crate::tickets::{image, office};

const F10: Key = Key::KEY_F10;
const MIC: &str = "Mic";
const SEND: &str = "Send";
const CANCEL: &str = "Cancel";
const TEXT: &str = "Description";

impl Desktop {
    /// The window gives its picture some frames after the key.
    fn report(&mut self) {
        self.app.ui.input.push(Event::Key {
            key: F10,
            modifiers: Modifiers::default(),
        });
        self.advance(FRAME);
        assert!(self.app.ui.wants_shot);
        self.frame();
        assert!(!self.app.ui.wants_shot);
        assert!(self.app.feedback().unwrap().is_loading());
        self.app.ui.shot = Some(Ok(image()));
        self.frame();
        assert!(!self.app.feedback().unwrap().is_loading());
    }

    fn reports(&self) -> bool {
        self.app.feedback().is_some()
    }
}

fn count(floor: &FakeFloor) -> usize {
    floor.view().tickets.tickets.len()
}

#[test]
fn a_report_becomes_a_ticket_of_the_open_floor() {
    let (first, second) = (office(), floor(2, "/projects/beta", &["Mira"]));
    let mut desktop = Desktop::new(&[first.clone(), second.clone()]);
    desktop.key(F10);
    desktop.sees(&["BUG REPORT", "Screenshot", TEXT]);
    desktop.write("The lamp is dark\n");
    // The picture is not there yet.
    assert!(!desktop.offers(SEND) && desktop.pixels().is_empty());
    desktop.app.ui.shot = Some(Ok(image()));
    desktop.frame();
    assert_eq!(desktop.pixels().len(), 1);
    // A second F10 changes nothing.
    desktop.key(F10);
    assert!(!desktop.app.ui.wants_shot && desktop.shows("The lamp is dark"));
    desktop.key(Key::KEY_ENTER);
    desktop.write("Since noon");
    desktop.press(SEND, "");
    desktop.frame();
    assert!(!desktop.reports());
    assert_eq!((count(&first), count(&second)), (1, 0));
    let view = first.view();
    let ticket = &view.tickets.tickets[0].ticket;
    assert_eq!(ticket.title, "The lamp is dark");
    assert!(ticket.body.starts_with("The lamp is dark"));
    assert!(
        ticket
            .body
            .ends_with("Since noon\n\n![screenshot.png](attachment:screenshot.png)")
    );
    assert_eq!(ticket.attachments[0].name, "screenshot.png");
    // The ticket comes out of the machine.
    desktop.wait(1.0);
    desktop.sees(&["+ #1 The lamp is dark"]);
}

#[test]
fn a_report_needs_a_text() {
    let floor = office();
    let mut desktop = Desktop::new(std::slice::from_ref(&floor));
    desktop.report();
    assert!(!desktop.offers(SEND));
    desktop.write("  ");
    assert!(!desktop.offers(SEND));
    desktop.write("a");
    assert!(desktop.offers(SEND));
    desktop.press(CANCEL, "");
    assert!(!desktop.reports());
    // The next report is empty, and an old picture is not for it.
    desktop.app.ui.shot = Some(Ok(image()));
    desktop.key(F10);
    assert!(desktop.app.feedback().unwrap().is_loading());
    desktop.write("b");
    assert!(!desktop.offers(SEND));
    desktop.key(Key::KEY_ESCAPE);
    assert!(!desktop.reports());
    assert_eq!(count(&floor), 0);
}

#[test]
fn the_windows_behind_a_report_get_no_input() {
    let mut desktop = Desktop::new(&[alpha()]);
    // The bubble.
    desktop.click_worker(1);
    desktop.write("Hello");
    desktop.report();
    desktop.write("A bug");
    desktop.click_at(FLOOR);
    desktop.key(Key::KEY_ESCAPE);
    assert!(!desktop.reports());
    assert_eq!(desktop.draft(), "Hello");
    desktop.write(" you");
    assert_eq!(desktop.draft(), "Hello you");
    desktop.key(Key::KEY_ESCAPE);
    assert!(desktop.app.bubble().is_none());

    // The computer.
    desktop.key(Key::KEY_ONE);
    let draft = desktop.typed().to_owned();
    desktop.report();
    desktop.write("1");
    desktop.key(Key::KEY_ENTER);
    desktop.press(CANCEL, "");
    assert_eq!(desktop.typed(), draft);
    desktop.key(Key::KEY_ESCAPE);
    assert!(desktop.app.computer().is_none());

    // A window of the room.
    desktop.click_at(desktop.prop(&PropKind::Whiteboard));
    assert!(desktop.has_window());
    desktop.report();
    desktop.key(Key::KEY_ESCAPE);
    assert!(desktop.has_window() && !desktop.reports());
}

#[test]
fn a_large_image_behind_a_report_stays() {
    let files = Files::new();
    let mut desktop = Desktop::new(std::slice::from_ref(&files.floor));
    files.picture(1, "shot.png", (300, 200), desktop.now);
    desktop.open_printer();
    desktop.press(VIEW_IMAGE, "");
    desktop.settle();
    desktop.sees(&["100%"]);
    desktop.report();
    desktop.write("+");
    let place = desktop.control(TEXT, "").unwrap().center();
    desktop.wheel(place, 3.0);
    desktop.sees(&["BUG REPORT", "100%"]);
    desktop.key(Key::KEY_ESCAPE);
    assert!(!desktop.reports() && desktop.offers(TO_PRINTER));
    desktop.sees(&["100%"]);
}

#[test]
fn a_failed_report_stays() {
    let floor = office();
    let mut desktop = Desktop::new(std::slice::from_ref(&floor));
    desktop.report();
    desktop.write("A bug");
    floor.fail_next("The disk is full.");
    desktop.press(SEND, "");
    desktop.frame();
    desktop.sees(&["The disk is full.", "A bug"]);
    assert_eq!((desktop.pixels().len(), count(&floor)), (1, 0));
    desktop.press(SEND, "");
    desktop.frame();
    assert!(!desktop.reports());
    assert_eq!(floor.view().tickets.tickets[0].ticket.attachments.len(), 1);

    // Nothing changes while the engine saves.
    floor.hold_saves();
    desktop.report();
    desktop.write("Second");
    desktop.press(SEND, "");
    desktop.key(Key::KEY_ESCAPE);
    assert!(desktop.reports() && !desktop.offers(CANCEL) && !desktop.offers(SEND));
    floor.finish_save(None);
    desktop.frame();
    assert!(!desktop.reports());
    assert_eq!(count(&floor), 2);

    // Without a picture, the text can go alone.
    desktop.key(F10);
    desktop.app.ui.shot = Some(Err("Could not make the screenshot: no memory".into()));
    desktop.write("Third");
    desktop.sees(&["Could not make the screenshot: no memory"]);
    desktop.press(SEND, "");
    desktop.frame();
    let view = floor.view();
    let ticket = &view.tickets.tickets.last().unwrap().ticket;
    assert_eq!(
        (ticket.body.as_str(), ticket.attachments.len()),
        ("Third", 0)
    );
}

#[test]
fn a_report_has_the_microphone() {
    let floor = office();
    let mut desktop = Desktop::new(std::slice::from_ref(&floor));
    // The recording of the computer ends. Its words are not for the report.
    desktop.key(Key::KEY_ONE);
    desktop.press(MIC, "");
    desktop.settings.take_calls();
    desktop.report();
    assert_eq!(desktop.settings.take_calls(), [SettingsCall::StopDictation]);
    desktop.settings.finish();
    desktop.frame();
    desktop.press(MIC, "");
    desktop.settings.say("the lamp");
    desktop.frame();
    desktop.sees(&["the lamp", "Rec"]);
    // Send waits for the last text.
    desktop.press(SEND, "");
    assert!(desktop.reports() && count(&floor) == 0);
    desktop.settings.say("is dark");
    desktop.settings.finish();
    desktop.frame();
    desktop.frame();
    assert!(!desktop.reports());
    assert_eq!(
        floor.view().tickets.tickets[0].ticket.title,
        "the lamp is dark"
    );
    assert_eq!(desktop.typed(), "");

    desktop.report();
    desktop.press(MIC, "");
    desktop.key(Key::KEY_ESCAPE);
    desktop.frame();
    assert!(!desktop.settings.dictation().recording);
    assert!(!desktop.reports());
}

#[test]
fn a_report_needs_an_open_floor() {
    let mut desktop = Desktop::closed(&[office()]);
    desktop.frame();
    desktop.key(F10);
    assert!(!desktop.app.ui.wants_shot && !desktop.reports());
    desktop.app.open(PROJECT.as_ref());
    desktop.frame();
    desktop.click_at(desktop.prop(&PropKind::Elevator));
    assert!(desktop.app.directory().is_some());
    desktop.key(F10);
    assert!(!desktop.reports());
}

#[test]
fn a_report_fits_in_a_small_window() {
    let mut desktop = Desktop::new(&[office()]);
    desktop.size = (640, 360);
    desktop.frame();
    desktop.report();
    desktop.write("A bug");
    let window = Rect::at(0, 0, 640, 360);
    let parts = [TEXT, MIC, SEND, CANCEL].map(|name| desktop.control(name, "").unwrap());
    let picture = desktop.pixels()[0];
    for part in parts.iter().chain([&picture]) {
        assert!(part.width > 0.0 && part.height > 0.0);
        assert!(window.contains(part.center()) && part.bottom() <= window.bottom());
    }
    assert!(picture.right() < parts[0].x);
    assert!(parts[0].bottom() < parts[2].y);
}
