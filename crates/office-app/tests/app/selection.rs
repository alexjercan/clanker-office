//! The texts that nobody can edit: select a part with the pointer, and copy it.

use std::sync::Arc;

use office_app::input::Key;
use office_app::ui::canvas::Point;
use office_app::ui::refs::REFERENCE;
use office_core::ticket::TicketSource;
use office_core::todo::TodoStatus;
use office_sim::map::PropKind;
use serde_json::json;

use crate::back::page;
use crate::common::{FakeFloor, assistant, todos, user};
use crate::computer::call;
use crate::desktop::{CELL, Desktop, FRAME, HELD, alpha};
use crate::mails::{lines, text};
use crate::printer::Files;
use crate::tickets::{form, office};

const NOON: i64 = 43_200;

impl Desktop {
    /// The left end and the right end of a text on one row.
    fn ends(&self, text: &str) -> (Point, Point) {
        let area = self
            .find(text)
            .unwrap_or_else(|| panic!("no {text} in:\n{}", self.text()));
        let y = area.y + CELL;
        (Point::new(area.x, y), Point::new(area.x + area.width, y))
    }

    /// Drag from the start of a text to the end of another one.
    pub fn mark(&mut self, first: &str, last: &str) {
        let (from, to) = (self.ends(first).0, self.ends(last).1);
        self.hold(from);
        self.drag_to(to);
        self.point(to);
    }

    /// What Ctrl+C copies now.
    pub fn copy(&mut self) -> Option<String> {
        self.copied = None;
        self.key_with(Key::KEY_C, HELD);
        self.copied.take()
    }

    fn selected(&self) -> &str {
        self.app.ui.selection.text()
    }
}

fn chat(message: &str) -> (Arc<FakeFloor>, Desktop) {
    let floor = alpha();
    floor.set_transcript(1, &[user("Question"), assistant(message)]);
    let mut desktop = Desktop::new(std::slice::from_ref(&floor));
    desktop.open_desk(1);
    (floor, desktop)
}

#[test]
fn a_drag_selects_a_part_of_a_message() {
    let (_, mut desktop) = chat("The build passed today.\n\nSecond part.");
    assert_eq!(desktop.copy(), None);
    desktop.mark("build", "passed");
    assert_eq!(desktop.copy().unwrap(), "build passed");
    // The other direction, and over a paragraph.
    let (from, to) = (desktop.ends("Second").1, desktop.ends("today").0);
    desktop.hold(from);
    desktop.drag_to(to);
    assert_eq!(desktop.selected(), "today.\n\nSecond");
    desktop.point(to);
    assert_eq!(desktop.copy().unwrap(), "today.\n\nSecond");
}

#[test]
fn a_wrapped_line_has_no_line_end() {
    let long = "word ".repeat(60) + "end";
    let (_, mut desktop) = chat(&long);
    let (from, to) = (desktop.find("word word").unwrap(), desktop.ends("end").1);
    // Three clicks select the line with all its rows.
    let at = Point::new(from.x + 1.0, from.y + CELL);
    for _ in 0..3 {
        desktop.click_at(at);
    }
    assert_eq!(desktop.copy().unwrap(), long);
    assert!(to.y > 0.0);
}

#[test]
fn two_clicks_select_a_word() {
    let (_, mut desktop) = chat("The build passed today.");
    let (from, to) = desktop.ends("passed");
    // Also at the right half of the last character.
    for x in [from.x + 1.0, to.x - 1.0] {
        desktop.wait(1.0);
        let at = Point::new(x, from.y);
        desktop.click_at(at);
        assert_eq!(desktop.copy(), None);
        desktop.click_at(at);
        assert_eq!(desktop.copy().unwrap(), "passed");
    }
    // A slow second click is a new one.
    desktop.wait(1.0);
    desktop.click_at(from);
    desktop.wait(1.0);
    desktop.click_at(from);
    assert_eq!(desktop.copy(), None);
}

#[test]
fn escape_and_a_click_clear_the_selection() {
    let (_, mut desktop) = chat("The build passed today.");
    desktop.mark("build", "passed");
    desktop.key(Key::KEY_ESCAPE);
    assert_eq!((desktop.selected(), page(&desktop)), ("", "chat"));
    desktop.key(Key::KEY_ESCAPE);
    assert_eq!(page(&desktop), "room");

    desktop.open_desk(1);
    desktop.mark("build", "passed");
    desktop.wait(1.0);
    let after = desktop.ends("today").1;
    desktop.click_at(after);
    assert_eq!(desktop.selected(), "");

    // Another window does not have it, and the window has no old selection when it comes back.
    desktop.mark("build", "passed");
    desktop.key(Key::KEY_ESCAPE);
    desktop.key(Key::KEY_ESCAPE);
    desktop.open_desk(1);
    assert_eq!(desktop.copy(), None);
}

#[test]
fn only_one_text_has_a_selection() {
    let (_, mut desktop) = chat("The build passed today.");
    desktop.write("My draft");
    desktop.key_with(Key::KEY_A, HELD);
    assert_eq!(desktop.copy().unwrap(), "My draft");
    desktop.mark("build", "passed");
    assert_eq!(desktop.copy().unwrap(), "build passed");
    // The text goes to the end of the draft and does not replace it.
    desktop.write("!");
    assert_eq!(desktop.selected(), "");
    assert_eq!(desktop.typed(), "My draft!");
    desktop.mark("build", "passed");
    desktop.click("My draft!");
    assert_eq!(desktop.selected(), "");
    desktop.key_with(Key::KEY_A, HELD);
    assert_eq!(desktop.copy().unwrap(), "My draft!");
}

#[test]
fn a_drag_over_a_chip_does_not_open_it() {
    let floor = office();
    let work = (5, "Write the export", TodoStatus::Pending, None, None);
    floor.change(|view| view.todos = todos(&[work]).into());
    let body = "See to-do #5 now.";
    floor
        .save(None, form("Export", body), TicketSource::user())
        .unwrap();
    let mut desktop = Desktop::new(std::slice::from_ref(&floor));
    desktop.open_tickets();
    desktop.press("Ticket", "Export");
    let chip = desktop.control(REFERENCE, "Todo #5").unwrap();
    let from = chip.center();
    let to = desktop.ends("now.").1;
    desktop.hold(from);
    desktop.drag_to(to);
    desktop.point(to);
    assert_eq!(page(&desktop), "tickets");
    assert!(
        desktop.selected().ends_with(" now."),
        "{}",
        desktop.selected()
    );
    desktop.mark("See", "now.");
    assert_eq!(desktop.copy().unwrap(), "See Todo #5 now.");

    // The chip opens when the button goes up at the same place.
    desktop.hold(from);
    assert_eq!(page(&desktop), "tickets");
    desktop.point(from);
    assert_eq!(page(&desktop), "whiteboard");
}

#[test]
fn a_mail_and_a_file_have_text_to_select() {
    let floor = office();
    floor.mail(1, None, "Names", text("First **bold** words."), NOON);
    let mut desktop = Desktop::new(std::slice::from_ref(&floor));
    desktop.open_mail();
    desktop.mark("First", "words.");
    assert_eq!(desktop.copy().unwrap(), "First bold words.");
    // Another mail does not have the selection.
    floor.mail(1, None, "Other", text("Other text."), NOON + 1);
    desktop.frame();
    desktop.press("Mail", "Other");
    assert_eq!(desktop.selected(), "");

    let files = Files::new();
    let now = 43_200;
    files.present(
        1,
        "report.md",
        "# Report\n\n- One `test`\n- Two\n",
        now - 30,
    );
    let mut desktop = files.desktop();
    desktop.open_printer();
    desktop.show_file("report.md");
    desktop.mark("- One", "Two");
    assert_eq!(desktop.copy().unwrap(), "- One test\n- Two");
}

#[test]
fn a_drag_below_the_mail_scrolls_it() {
    let floor = office();
    floor.mail(1, None, "Long", text(&lines(80)), NOON);
    let mut desktop = Desktop::new(std::slice::from_ref(&floor));
    desktop.open_mail();
    let first = lines(80).lines().next().unwrap().to_owned();
    let from = desktop.ends(&first).0;
    desktop.hold(from);
    desktop.drag_to(Point::new(from.x + 60.0, desktop.size.1 as f32 - 1.0));
    let before = desktop.selected().lines().count();
    for _ in 0..600 {
        desktop.advance(FRAME);
    }
    // The list still shows the first line.
    assert!(!desktop.shows("Line 1 of it"));
    let last = lines(80).trim_end().lines().last().unwrap().to_owned();
    assert!(desktop.shows(&last), "{}", desktop.text());
    assert!(desktop.selected().lines().count() > before);
    assert!(desktop.selected().starts_with(&first));
}

#[test]
fn the_whiteboard_keeps_its_own_selection() {
    let floor = office();
    let work = (5, "Write the export", TodoStatus::Pending, None, None);
    floor.change(|view| view.todos = todos(&[work]).into());
    let mut desktop = Desktop::new(std::slice::from_ref(&floor));
    desktop.open(&PropKind::Whiteboard);
    desktop.press("To-do", "Write the export");
    desktop.press("Edit", "");
    desktop.fill("Description", "Some words here");
    desktop.mark("Some", "words");
    assert_eq!(desktop.selected(), "");
    assert_eq!(desktop.copy().unwrap(), "Some words");
}

#[test]
fn a_message_of_a_meeting_has_text_to_select() {
    let floor = office();
    let mut desktop = Desktop::new(std::slice::from_ref(&floor));
    desktop.open(&PropKind::CoffeeTable);
    desktop.press("Tab", "All-Hands");
    desktop.send("Lunch is at noon today");
    desktop.mark("Lunch", "noon");
    assert_eq!(desktop.copy().unwrap(), "Lunch is at noon");
}

#[test]
fn the_output_of_a_tool_has_text_to_select() {
    let floor = alpha();
    let call = call("bash", json!({"command": "make"}), "line one\nline two");
    floor.set_transcript(1, &[call]);
    let mut desktop = Desktop::new(std::slice::from_ref(&floor));
    desktop.open_desk(1);
    desktop.press("bash", "");
    desktop.mark("line one", "line two");
    assert_eq!(desktop.copy().unwrap(), "line one\nline two");
    // A click still copies the complete text.
    desktop.wait(1.0);
    desktop.copied = None;
    desktop.click("line two");
    assert!(desktop.copied.take().unwrap().ends_with("line two"));
}
