//! Several open windows: their order, their places, the keyboard, and the one recording.

use std::sync::Arc;

use office_app::input::{Key, Modifiers};
use office_app::ui::canvas::{Draw, Point};
use office_app::ui::jobs::Jobs;
use office_app::ui::prop::Page;
use office_app::ui::refs::REFERENCE;
use office_core::api::{FloorApi, SettingsApi};
use office_core::ids::TodoId;
use office_core::todo::{TodoChange, TodoFields};
use office_sim::map::{PropKind, View};

use crate::common::{FakeFloor, SettingsCall, agent_id, floor_id};
use crate::desktop::{Desktop, FLOOR, HELD, PROJECT, alpha, floor};
use crate::mails::text;
use crate::tickets::install_bays;
use crate::work::ready;

const ALT: Modifiers = Modifiers {
    shift: false,
    control: false,
    alt: true,
    logo: false,
};
const SMALL: (i32, i32) = (640, 360);
const NORMAL: (i32, i32) = (960, 512);
const RECORDING: &str = "Recording in Boss";
/// The room beside a bubble in the middle.
const FLOOR_BESIDE: Point = Point::new(150.0, 800.0);

impl Desktop {
    /// Open the window of a prop that another window can cover.
    fn show(&mut self, kind: &PropKind) {
        if let Some(front) = self.app.windows().last()
            && self.app.window_area(front).unwrap().contains(FLOOR)
        {
            self.put_aside(front);
        }
        self.click_at(FLOOR);
        self.open(kind);
    }

    fn focused(&self) -> Option<String> {
        self.app.focus()
    }

    fn is_recording(&self) -> bool {
        self.settings.dictation().recording
    }

    fn area(&self, title: &str) -> office_app::ui::canvas::Rect {
        self.app.window_area(title).expect(title)
    }

    fn title(&self, title: &str) -> Point {
        let area = self.area(title);
        Point::new(area.x + 40.0, area.y + 6.0)
    }

    fn click_title(&mut self, title: &str) {
        self.click_at(self.title(title));
    }

    /// The edge of the window shows that it has the keyboard.
    fn is_marked(&self, title: &str) -> bool {
        let area = self.area(title);
        let active = self.app.ui.theme.border_active;
        self.app.ui.canvas.commands.iter().any(|command| {
            matches!(command, Draw::Fill { area: fill, color }
                if *color == active && fill.y == area.y && fill.width > area.width / 2.0
                    && area.contains(fill.center()))
        })
    }
}

/// The click on the doors must not close the directory again, also if its box is not over them.
#[test]
fn the_doors_of_the_elevator_open_the_directory() {
    for size in [
        SMALL,
        NORMAL,
        (1280, 720),
        (1440, 900),
        (1920, 1080),
        (2560, 1440),
    ] {
        for has_windows in [false, true] {
            let mut desktop = Desktop::new(&[alpha()]);
            desktop.size = size;
            desktop.frame();
            if has_windows {
                // A new window can cover the doors.
                desktop.key(Key::KEY_ONE);
                desktop.press("Mic", "");
                if size != SMALL {
                    desktop.put_aside("Boss");
                }
                desktop.app.show(Page::Whiteboard);
                desktop.frame();
                if size != SMALL {
                    desktop.put_aside("Whiteboard");
                }
            }
            if size == SMALL {
                // The other windows wait behind their tabs. The doors are at the end of the room.
                if has_windows {
                    desktop.press("Tab", "Room");
                }
                desktop.point(Point::new(size.0 as f32 / 2.0, 30.0));
                desktop.wait(2.0);
            }
            let windows = desktop.app.windows();
            let mut doors = desktop.prop(&PropKind::Elevator);
            if size == SMALL {
                let center = View::fit(size.0, size.1);
                doors.y += (center.moved(size.0, size.1, 0, size.1).y - center.y) as f32;
            }
            desktop.click_at(doors);
            assert!(desktop.app.directory().is_some(), "{size:?} {has_windows}");
            desktop.wait(0.5);
            assert!(desktop.app.directory().is_some(), "{size:?} {has_windows}");
            assert_eq!(desktop.app.windows(), windows);
            // The same as with the keys: the recording ends, and its last text arrives.
            assert!(!desktop.is_recording());
            if has_windows {
                desktop.settings.say("the end");
                desktop.settings.finish();
                desktop.frame();
                assert_eq!(
                    desktop.settings.take_calls().last(),
                    Some(&SettingsCall::StopDictation)
                );
            }
            // The next click outside closes it.
            desktop.click_at(Point::new(1.0, size.1 as f32 - 1.0));
            assert!(desktop.app.directory().is_none(), "{size:?}");
        }
    }
}

/// The computer of Boss, the printer and the whiteboard. No window covers the title of another one.
fn three() -> Desktop {
    let mut desktop = Desktop::new(&[alpha()]);
    desktop.key(Key::KEY_ONE);
    desktop.show(&PropKind::Printer);
    desktop.move_window("Printer", Point::new(700.0, 420.0));
    desktop.show(&PropKind::Whiteboard);
    desktop.move_window("Whiteboard", Point::new(760.0, 380.0));
    assert_eq!(desktop.app.windows(), ["Boss", "Printer", "Whiteboard"]);
    desktop
}

/// Boss records, and the printer has the keyboard.
fn records() -> Desktop {
    let mut desktop = Desktop::new(&[alpha()]);
    desktop.key(Key::KEY_ONE);
    desktop.press("Mic", "");
    desktop.show(&PropKind::Printer);
    assert_eq!(desktop.focused().as_deref(), Some("Printer"));
    desktop
}

#[test]
fn a_click_brings_a_window_to_the_front() {
    let mut desktop = three();
    assert_eq!(desktop.focused().as_deref(), Some("Whiteboard"));
    desktop.click_title("Printer");
    assert_eq!(desktop.app.windows(), ["Boss", "Whiteboard", "Printer"]);
    assert_eq!(desktop.focused().as_deref(), Some("Printer"));
    // Only this window gets the text.
    desktop.click_title("Boss");
    desktop.write("Hello");
    assert_eq!(desktop.typed(), "Hello");
    desktop.click_title("Whiteboard");
    desktop.write("Not for Boss");
    assert_eq!(desktop.typed(), "Hello");

    // The room takes the keyboard, and all windows stay.
    desktop.click_at(FLOOR);
    assert_eq!(desktop.focused(), None);
    assert_eq!(desktop.app.windows(), ["Printer", "Boss", "Whiteboard"]);
}

/// The user points at a window to use it, and clicks it to have it in front.
#[test]
fn the_pointer_selects_a_window_and_a_click_raises_it() {
    let mut desktop = three();
    let order = ["Boss", "Printer", "Whiteboard"];
    desktop.point(desktop.title("Boss"));
    assert_eq!(desktop.focused().as_deref(), Some("Boss"));
    assert_eq!(desktop.app.windows(), order);
    assert!(desktop.is_marked("Boss") && !desktop.is_marked("Whiteboard"));
    desktop.write("Hello");
    assert_eq!(desktop.typed(), "Hello");

    // The room does not take the keyboard until a click.
    desktop.point(FLOOR);
    assert_eq!(desktop.focused().as_deref(), Some("Boss"));
    desktop.point(desktop.title("Printer"));
    assert_eq!(desktop.app.windows(), order);
    desktop.click_at(desktop.title("Printer"));
    assert_eq!(desktop.app.windows(), ["Boss", "Whiteboard", "Printer"]);
    desktop.click_at(FLOOR);
    assert_eq!(desktop.focused(), None);
}

#[test]
fn escape_closes_the_window_at_the_pointer() {
    let mut desktop = three();
    desktop.point(desktop.title("Printer"));
    desktop.key(Key::KEY_ESCAPE);
    assert_eq!(desktop.app.windows(), ["Boss", "Whiteboard"]);
    assert_eq!(desktop.focused().as_deref(), Some("Whiteboard"));
    // The next Escape is for the front window, until the pointer moves.
    desktop.point(desktop.title("Boss"));
    desktop.key(Key::KEY_ESCAPE);
    assert_eq!(desktop.app.windows(), ["Whiteboard"]);
}

#[test]
fn a_pointer_that_rests_does_not_select() {
    let mut desktop = three();
    // The keys start at the selected window, not at the front one.
    desktop.point(desktop.title("Boss"));
    desktop.key_with(Key::KEY_RIGHT, ALT);
    assert_eq!(desktop.focused().as_deref(), Some("Printer"));
    desktop.wait(0.5);
    assert_eq!(desktop.focused().as_deref(), Some("Printer"));

    desktop.point(desktop.title("Boss"));
    desktop.app.show(Page::ServerRack(Jobs::default()));
    desktop.wait(0.5);
    assert_eq!(desktop.focused().as_deref(), Some("Server Rack"));
    desktop.key(Key::KEY_ESCAPE);

    // The end of the directory is no move either.
    desktop.click_title("Printer");
    desktop.key_with(Key::KEY_SPACE, HELD);
    desktop.key(Key::KEY_S);
    desktop.point(desktop.title("Boss"));
    desktop.key(Key::KEY_ESCAPE);
    desktop.wait(0.5);
    assert_eq!(desktop.focused().as_deref(), Some("Printer"));
}

/// A notice hides the pointer from the windows. Its end is no move.
#[test]
fn a_notice_that_goes_away_does_not_select() {
    let floor = alpha();
    let mut desktop = Desktop::new(std::slice::from_ref(&floor));
    desktop.key(Key::KEY_ONE);
    floor.notice("The disk is full.");
    desktop.frame();
    let dismiss = desktop.control("Dismiss", "").unwrap().center();
    desktop.app.show(Page::Whiteboard);
    desktop.frame();
    desktop.move_window("Whiteboard", Point::new(dismiss.x - 300.0, dismiss.y - 3.0));
    desktop.click_title("Boss");
    assert!(desktop.area("Whiteboard").contains(dismiss));
    desktop.point(dismiss);
    assert_eq!(desktop.focused().as_deref(), Some("Boss"));
    desktop.press("Dismiss", "");
    desktop.wait(0.5);
    assert!(!desktop.offers("Dismiss"));
    assert_eq!(desktop.focused().as_deref(), Some("Boss"));
    desktop.point(Point::new(dismiss.x + 1.0, dismiss.y));
    assert_eq!(desktop.focused().as_deref(), Some("Whiteboard"));
}

#[test]
fn the_way_back_to_a_floor_does_not_select() {
    let mut desktop = Desktop::new(&[alpha(), floor(2, "/projects/beta", &["Mira"])]);
    desktop.key(Key::KEY_ONE);
    desktop.put_aside("Boss");
    desktop.app.show(Page::Whiteboard);
    desktop.frame();
    let boss = desktop.title("Boss");
    desktop.click_title("Whiteboard");
    desktop.app.visit(floor_id(2));
    desktop.point(boss);
    desktop.app.visit(floor_id(1));
    desktop.wait(0.5);
    assert_eq!(desktop.focused().as_deref(), Some("Whiteboard"));
}

#[test]
fn a_drag_over_another_window_does_not_select_it() {
    let mut desktop = three();
    desktop.hold(desktop.title("Boss"));
    desktop.drag_to(desktop.title("Whiteboard"));
    assert_eq!(desktop.focused().as_deref(), Some("Boss"));
}

/// The outline of a bubble is on its paper.
#[test]
fn the_pointer_selects_a_bubble() {
    let mut desktop = Desktop::new(&[alpha()]);
    desktop.click_worker(2);
    desktop.frame();
    assert!(desktop.is_marked("Helper"));
    desktop.click_at(FLOOR_BESIDE);
    assert_eq!(desktop.focused(), None);
    assert!(!desktop.is_marked("Helper"));
    desktop.point(desktop.area("Helper").center());
    assert!(desktop.is_marked("Helper"));
    desktop.key(Key::KEY_ESCAPE);
    assert!(desktop.app.windows().is_empty());
}

#[test]
fn a_prop_and_an_agent_have_only_one_window() {
    let mut desktop = three();
    desktop.click_at(desktop.prop(&PropKind::Printer));
    assert_eq!(desktop.app.windows(), ["Boss", "Whiteboard", "Printer"]);
    desktop.click_at(FLOOR);
    desktop.key(Key::KEY_ONE);
    assert_eq!(desktop.app.windows(), ["Whiteboard", "Printer", "Boss"]);
}

#[test]
fn a_window_moves_with_its_title() {
    let mut desktop = Desktop::new(&[alpha()]);
    desktop.open(&PropKind::Printer);
    let before = desktop.area("Printer");
    desktop.move_window("Printer", Point::new(300.0, 200.0));
    let after = desktop.area("Printer");
    assert_eq!((after.x, after.y), (300.0, 200.0));
    assert_eq!((after.width, after.height), (before.width, before.height));

    // The content does not move the window.
    let inside = after.center();
    desktop.hold(inside);
    desktop.drag_to(Point::new(inside.x + 50.0, inside.y + 50.0));
    desktop.point(FLOOR);
    assert_eq!(desktop.area("Printer"), after);

    // A part of the title stays in the office.
    let (width, height) = (desktop.size.0 as f32, desktop.size.1 as f32);
    desktop.move_window("Printer", Point::new(5000.0, 5000.0));
    let area = desktop.area("Printer");
    assert!(area.x < width && area.y < height, "{area:?}");
    desktop.move_window("Printer", Point::new(-5000.0, -5000.0));
    let area = desktop.area("Printer");
    assert!(area.right() > 0.0 && area.y >= 0.0, "{area:?}");
}

/// Also if another window is there.
#[test]
fn a_new_window_opens_in_the_middle_and_in_front() {
    for size in [NORMAL, (1440, 900)] {
        let mut desktop = Desktop::new(&[alpha()]);
        desktop.size = size;
        desktop.frame();
        let is_new = |desktop: &Desktop, title: &str| {
            let (area, focus) = (desktop.area(title), desktop.focused());
            let middle = Point::new(size.0 as f32 / 2.0, size.1 as f32 / 2.0);
            let (x, y) = (area.center().x - middle.x, area.center().y - middle.y);
            assert!(x.abs() <= 1.0 && y.abs() <= 1.0, "{title}: {area:?}");
            assert_eq!(focus.as_deref(), Some(title));
            assert_eq!(desktop.app.windows().last().unwrap(), title);
        };
        desktop.key(Key::KEY_ONE);
        is_new(&desktop, "Boss");
        for page in [Page::Whiteboard, Page::ServerRack(Jobs::default())] {
            desktop.app.show(page);
            desktop.frame();
            is_new(&desktop, &desktop.focused().unwrap());
        }
        assert_eq!(desktop.app.windows().len(), 3);
        for title in ["Server Rack", "Whiteboard", "Boss"] {
            assert_eq!(desktop.focused().as_deref(), Some(title));
            desktop.press("X", "");
        }
        desktop.click_worker(2);
        assert!(desktop.app.bubble().is_some());
        is_new(&desktop, "Helper");
        desktop.press("x", "");
        desktop.open(&PropKind::Clock);
        is_new(&desktop, "Office Settings");
    }
}

/// A window that the user moved keeps its place.
#[test]
fn a_smaller_office_takes_its_windows_with_it() {
    let mut desktop = Desktop::new(&[alpha()]);
    desktop.size = NORMAL;
    desktop.key(Key::KEY_ONE);
    desktop.show(&PropKind::ServerRack);
    desktop.move_window("Server Rack", Point::new(400.0, 170.0));
    desktop.size = (800, 420);
    desktop.frame();
    for title in ["Boss", "Server Rack"] {
        let area = desktop.area(title);
        assert!(
            area.right() <= 800.0 && area.bottom() <= 420.0,
            "{title} {area:?}"
        );
    }
}

#[test]
fn alt_and_an_arrow_go_through_the_windows() {
    let mut desktop = three();
    let mut next = |key| {
        desktop.key_with(key, ALT);
        desktop.focused().unwrap()
    };
    assert_eq!(next(Key::KEY_RIGHT), "Boss");
    assert_eq!(next(Key::KEY_RIGHT), "Printer");
    assert_eq!(next(Key::KEY_RIGHT), "Whiteboard");
    assert_eq!(next(Key::KEY_LEFT), "Printer");
    assert_eq!(desktop.app.windows().last().unwrap(), "Printer");
    // From the room, the first step goes to the front window.
    desktop.click_at(FLOOR);
    desktop.key_with(Key::KEY_LEFT, ALT);
    assert_eq!(desktop.focused().as_deref(), Some("Printer"));
}

#[test]
fn escape_and_the_button_close_one_window() {
    let mut desktop = three();
    desktop.key(Key::KEY_ESCAPE);
    assert_eq!(desktop.app.windows(), ["Boss", "Printer"]);
    assert_eq!(desktop.focused().as_deref(), Some("Printer"));
    desktop.click_title("Boss");
    desktop.write("A draft");
    desktop.press("X", "");
    assert_eq!(desktop.app.windows(), ["Printer"]);
    desktop.key(Key::KEY_ESCAPE);
    assert!(desktop.app.windows().is_empty());
    // Nothing is open, so Escape does nothing.
    desktop.key(Key::KEY_ESCAPE);
    desktop.key(Key::KEY_ONE);
    assert_eq!(desktop.typed(), "A draft");
}

#[test]
fn escape_in_the_room_keeps_the_windows() {
    let mut desktop = three();
    desktop.click_at(FLOOR);
    desktop.key(Key::KEY_ESCAPE);
    assert_eq!(desktop.app.windows().len(), 3);
}

#[test]
fn the_elevator_is_in_front_of_the_windows() {
    let mut desktop = three();
    desktop.key_with(Key::KEY_SPACE, HELD);
    desktop.key(Key::KEY_S);
    assert!(desktop.app.directory().is_some());
    desktop.key(Key::KEY_ESCAPE);
    assert!(desktop.app.directory().is_none());
    assert_eq!(desktop.app.windows().len(), 3);
}

#[test]
fn the_windows_of_a_floor_wait_for_the_user() {
    let mut desktop = Desktop::new(&[alpha(), floor(2, "/projects/beta", &["Mira"])]);
    desktop.key(Key::KEY_ONE);
    desktop.press("Mic", "");
    desktop.app.visit(floor_id(2));
    desktop.frame();
    assert!(desktop.app.windows().is_empty());
    assert!(!desktop.is_recording());
    desktop.app.visit(floor_id(1));
    desktop.frame();
    assert_eq!(desktop.app.windows(), ["Boss"]);
}

#[test]
fn a_small_office_shows_one_window_and_its_tabs() {
    let mut desktop = Desktop::new(&[alpha()]);
    desktop.size = SMALL;
    desktop.frame();
    assert!(desktop.items("Tab").is_empty());
    desktop.key(Key::KEY_ONE);
    desktop.write("A draft");
    desktop.press("Tab", "Room");
    desktop.key(Key::KEY_TWO);
    assert_eq!(desktop.items("Tab"), ["Room", "Boss", "Helper"]);
    let area = desktop.area("Helper");
    assert_eq!((area.width, area.bottom()), (640.0, 360.0));
    assert_eq!(desktop.items("Mic").len(), 1, "the other one is hidden");

    desktop.press("Tab", "Boss");
    assert_eq!(desktop.typed(), "A draft");
    // X closes only this window, and the next one shows.
    desktop.press("X", "");
    assert_eq!(desktop.items("Tab"), ["Room", "Helper"]);
    assert_eq!(desktop.focused().as_deref(), Some("Helper"));
    desktop.press("Tab", "Room");
    assert_eq!(desktop.focused(), None);
    assert!(desktop.items("X").is_empty() && !desktop.offers("Mic"));

    // In a larger office, they are beside each other again.
    desktop.size = NORMAL;
    desktop.frame();
    assert!(desktop.items("Tab").is_empty() && desktop.offers("Mic"));
}

#[test]
fn the_room_past_the_edge_of_a_small_office_has_no_tooltip() {
    let mut desktop = three();
    desktop.size = SMALL;
    desktop.point(Point::new(-1.0, -1.0));
    let text = desktop.text();
    for x in (0..SMALL.0).step_by(16) {
        desktop.point(Point::new(x as f32, -1.0));
        assert_eq!(desktop.text(), text, "at {x}");
    }
}

#[test]
fn a_recording_goes_on_while_the_user_works_in_other_windows() {
    let mut desktop = records();
    desktop.settings.say("hello");
    desktop.frame();
    desktop.move_window("Printer", Point::new(700.0, 300.0));
    desktop.wheel(desktop.area("Printer").center(), -1.0);
    desktop.click_at(FLOOR);
    desktop.settings.say("world");
    desktop.frame();
    assert_eq!(desktop.typed(), "hello world");
    assert!(desktop.is_recording());
    assert_eq!(
        desktop.settings.take_calls().last(),
        Some(&SettingsCall::StartDictation)
    );

    // The sign goes to the window, or ends the recording.
    assert_eq!(desktop.items("REC"), ["Boss"]);
    desktop.press("REC", "Boss");
    assert_eq!(desktop.focused().as_deref(), Some("Boss"));
    desktop.click_at(FLOOR);
    desktop.press("Stop recording", "");
    assert!(!desktop.is_recording());
    desktop.settings.say("again");
    desktop.settings.finish();
    desktop.frame();
    assert_eq!(desktop.typed(), "hello world again");
    assert!(!desktop.offers("REC"));
}

#[test]
fn control_r_works_only_in_the_window_that_records() {
    let mut desktop = records();
    desktop.key_with(Key::KEY_R, HELD);
    assert!(desktop.is_recording());
    desktop.sees(&[RECORDING]);
    // The way to the buttons of the question crosses another window.
    desktop.point(desktop.title("Boss"));
    assert_eq!(desktop.focused().as_deref(), Some("Printer"));
    desktop.sees(&[RECORDING]);
    // Escape answers the question, and the printer stays.
    desktop.key(Key::KEY_ESCAPE);
    assert!(!desktop.shows(RECORDING) && desktop.has_window());
    desktop.key_with(Key::KEY_R, HELD);
    desktop.press("Show", "");
    assert_eq!(desktop.focused().as_deref(), Some("Boss"));
    assert!(desktop.is_recording() && !desktop.shows(RECORDING));

    desktop.key_with(Key::KEY_R, HELD);
    assert!(!desktop.is_recording());
    desktop.settings.finish();
    desktop.frame();
    desktop.key_with(Key::KEY_R, HELD);
    assert!(desktop.is_recording());
}

/// There is one microphone.
#[test]
fn the_microphone_of_another_window_asks() {
    let mut desktop = Desktop::new(&[alpha()]);
    desktop.key(Key::KEY_TWO);
    desktop.move_window("Helper", Point::new(720.0, 300.0));
    desktop.click_at(FLOOR);
    desktop.key(Key::KEY_ONE);
    desktop.press("Mic", "");
    desktop.click_title("Helper");
    desktop.settings.take_calls();
    desktop.press("Mic", "");
    desktop.sees(&[RECORDING]);
    assert!(desktop.settings.take_calls().is_empty());
    desktop.press("Stop", "");
    assert_eq!(desktop.settings.take_calls(), [SettingsCall::StopDictation]);
    desktop.settings.say("for Boss");
    desktop.settings.finish();
    desktop.frame();
    assert_eq!(desktop.typed(), "");
    desktop.click_title("Boss");
    assert_eq!(desktop.typed(), "for Boss");
}

/// The service sends the last text after the window is gone.
#[test]
fn a_window_that_closes_keeps_the_last_text() {
    let floor = alpha();
    let mut desktop = Desktop::new(std::slice::from_ref(&floor));
    desktop.key(Key::KEY_ONE);
    desktop.press("Mic", "");
    desktop.settings.say("the first");
    desktop.frame();
    desktop.press("X", "");
    assert!(desktop.app.windows().is_empty() && !desktop.is_recording());
    desktop.settings.say("and the last");
    desktop.settings.finish();
    desktop.frame();
    desktop.wait(1.0);
    assert_eq!(floor.draft(agent_id(1)), "the first and the last");
    desktop.key(Key::KEY_ONE);
    assert_eq!(desktop.typed(), "the first and the last");
}

#[test]
fn a_hidden_window_of_a_small_office_records() {
    let mut desktop = Desktop::new(&[floor(1, PROJECT, &["Boss", "Helper"])]);
    desktop.size = SMALL;
    desktop.key(Key::KEY_ONE);
    desktop.press("Mic", "");
    desktop.press("Tab", "Room");
    desktop.key(Key::KEY_TWO);
    desktop.settings.say("still here");
    desktop.frame();
    assert!(desktop.is_recording());
    desktop.press("REC", "Boss");
    assert_eq!(desktop.typed(), "still here");
}

const IN_MAIL: &str = "Recording in Mail";

/// To-do #4 of Boss has work, and its description names mail #1 "Colors". Mail #2 "Names" is the newest.
fn linked() -> Arc<FakeFloor> {
    let floor = ready();
    install_bays(&floor);
    let colors = floor.mail(1, None, "Colors", text("Red? Not as in mail #2."), 43_100);
    let names = floor.mail(1, None, "Names", text("As in to-do #4."), 43_200);
    assert_eq!((colors.get(), names.get()), (1, 2));
    let fields = TodoFields {
        description: Some("See mail #1.".into()),
        ..TodoFields::default()
    };
    let id = TodoId::new(4).unwrap();
    floor
        .change_todos(TodoChange::Update { id, fields })
        .unwrap();
    floor
}

impl Desktop {
    /// Open the whiteboard with to-do #4, away from the place of a new window.
    fn show_todo(&mut self) {
        self.show(&PropKind::Whiteboard);
        self.press("To-do", "Draw the clock");
        self.move_window("Whiteboard", Point::new(100.0, 40.0));
        let text = self.control("To-do text", "").unwrap();
        self.wheel(text.center(), -9.0);
    }

    /// Record a reply to a mail.
    fn record_reply(&mut self, mail: &str) {
        self.open_mail();
        self.press("Mail", mail);
        self.press("Reply", "");
        self.settings.take_calls();
        self.press("Mic", "");
    }

    /// The link asks, and the recording of the window goes on with its box.
    fn keeps_recording(&mut self, window: &str, question: &str) {
        self.frame();
        assert_eq!(self.settings.take_calls(), [SettingsCall::StartDictation]);
        assert_eq!(self.focused().as_deref(), Some(window));
        self.sees(&[question]);
        self.press("Stop", "");
        self.settings.say("the last words");
        self.settings.finish();
        self.frame();
        assert_eq!(self.settings.take_calls(), [SettingsCall::StopDictation]);
        self.sees(&["the last words"]);
        assert!(!self.shows(question));
    }
}

#[test]
fn a_link_to_another_mail_keeps_the_recording_of_a_reply() {
    let mut desktop = Desktop::new(&[linked()]);
    desktop.show_todo();
    desktop.record_reply("Names");
    desktop.click_title("Whiteboard");
    desktop.go(REFERENCE, "Mail #1");
    desktop.keeps_recording("Mail", IN_MAIL);
    // Nothing records now, so the link works.
    desktop.click_title("Whiteboard");
    desktop.go(REFERENCE, "Mail #1");
    desktop.sees(&["Red?"]);
}

/// The link is in the window that records.
#[test]
fn a_link_in_the_mail_keeps_the_recording_of_its_reply() {
    let mut desktop = Desktop::new(&[linked()]);
    desktop.record_reply("Colors");
    desktop.go(REFERENCE, "Mail #2");
    desktop.keeps_recording("Mail", IN_MAIL);
}

#[test]
fn a_link_to_the_same_mail_does_not_ask() {
    let floor = linked();
    let id = TodoId::new(4).unwrap();
    let fields = TodoFields {
        description: Some("See mail #2.".into()),
        ..TodoFields::default()
    };
    floor
        .change_todos(TodoChange::Update { id, fields })
        .unwrap();
    let mut desktop = Desktop::new(&[floor]);
    desktop.show_todo();
    desktop.record_reply("Names");
    desktop.click_title("Whiteboard");
    desktop.go(REFERENCE, "Mail #2");
    assert_eq!(desktop.focused().as_deref(), Some("Mail"));
    assert!(desktop.is_recording() && !desktop.shows(IN_MAIL));
}

/// The way back of a window goes to the mail, and another window has the mail now.
#[test]
fn a_way_back_keeps_the_recording_of_another_window() {
    let mut desktop = Desktop::new(&[linked()]);
    desktop.open_mail();
    desktop.press("Mail", "Names");
    desktop.go(REFERENCE, "Todo #4");
    desktop.move_window("Whiteboard", Point::new(100.0, 40.0));
    desktop.record_reply("Colors");
    desktop.click_title("Whiteboard");
    desktop.go("< Mail", "");
    desktop.keeps_recording("Mail", IN_MAIL);
    assert_eq!(desktop.app.windows(), ["Whiteboard", "Mail"]);
}

#[test]
fn show_work_keeps_the_recording_of_a_chat() {
    for is_bubble in [false, true] {
        let mut desktop = Desktop::new(&[linked()]);
        if is_bubble {
            desktop.click_worker(1);
        } else {
            desktop.key(Key::KEY_ONE);
        }
        assert_eq!(desktop.app.bubble().is_some(), is_bubble);
        let name = desktop.focused().unwrap();
        desktop.settings.take_calls();
        desktop.press("Mic", "");
        desktop.show_todo();
        desktop.go("Show work", "");
        desktop.keeps_recording(&name, &format!("Recording in {name}"));
        assert_eq!(desktop.app.bubble().is_some(), is_bubble);
        desktop.click_title("Whiteboard");
        desktop.go("Show work", "");
        desktop.sees(&["#4 Draw the clock"]);
    }
}
