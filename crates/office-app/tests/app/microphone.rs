//! The microphone of the text boxes. The computer and the coffee table have their own tests.
use std::sync::Arc;

use office_app::input::Key;
use office_core::api::{Command, FloorApi, SettingsApi};
use office_core::mail::MailForm;
use office_core::todo::TodoStatus::Pending;
use office_core::work::WorkState;
use office_sim::map::PropKind;

use crate::common::{FakeFloor, SettingsCall, todos};
use crate::desktop::{Desktop, HELD, PROJECT, floor};
use crate::tickets::office;
use crate::work::{ready, work};

const MIC: &str = "Mic";
const REC: &str = "Rec";
const CREATE: &str = "Create ticket";
const LINE: &str = "Line";
const MISSING: &str = "Open the clock settings and select Dictation.";
const STOPPED: [SettingsCall; 2] = [SettingsCall::StartDictation, SettingsCall::StopDictation];
const CANCELED: [SettingsCall; 2] = [SettingsCall::StartDictation, SettingsCall::CancelDictation];

impl Desktop {
    /// All that the button does. The box gets "hello world again".
    fn dictate(&mut self) {
        self.settings.fail_next(MISSING);
        self.press(MIC, "");
        self.sees(&[MISSING]);
        self.press(MIC, "");
        assert!(!self.shows(MISSING));
        self.settings.say("hello world");
        self.frame();
        self.sees(&["hello world", REC]);
        // Ctrl+R does the same as a click.
        self.key_with(Key::KEY_R, HELD);
        assert!(!self.offers(REC) && !self.offers(MIC));
        self.finish("again");
        self.sees(&["hello world again"]);
        assert!(self.offers(MIC));
        self.settings.take_calls();
    }

    /// The last text arrives.
    fn finish(&mut self, text: &str) {
        self.settings.say(text);
        self.settings.finish();
        self.frame();
    }

    /// Escape stops the recording, and the window stays with the last text.
    fn escape_stops(&mut self) {
        self.settings.take_calls();
        self.press(MIC, "");
        self.key(Key::KEY_ESCAPE);
        assert_eq!(self.settings.take_calls(), STOPPED);
        self.finish("the end");
        self.sees(&["the end"]);
    }

    /// Start to record, and leave the box.
    fn loses(&mut self, leave: impl FnOnce(&mut Self)) {
        self.settings.take_calls();
        self.press(MIC, "");
        leave(self);
        assert_eq!(self.settings.take_calls(), CANCELED);
        assert!(!self.offers(REC));
    }
}

/// The other pages of the computer have their own boxes. The words must not go to the message.
#[test]
fn the_message_gives_the_microphone_to_the_other_pages() {
    for (page, open_box) in [("Settings", None), ("Work", Some("new 2"))] {
        let floor = ready();
        let mut desktop = Desktop::new(std::slice::from_ref(&floor));
        desktop.key(Key::KEY_ONE);
        desktop.press(MIC, "");
        desktop.settings.say("for Ada");
        desktop.frame();
        // Enter waits for the last text. The change of the page also ends this.
        desktop.key(Key::KEY_ENTER);
        desktop.settings.take_calls();
        floor.take_commands();
        desktop.press(page, "");
        assert_eq!(
            desktop.settings.take_calls(),
            [SettingsCall::CancelDictation]
        );
        if let Some(line) = open_box {
            desktop.press(LINE, line);
        }
        desktop.press(MIC, "");
        desktop.settings.say("for this box");
        desktop.frame();
        desktop.sees(&["for this box", REC]);

        desktop.press("Activity", "");
        assert!(desktop.offers(MIC) && !desktop.settings.dictation().recording);
        assert_eq!(desktop.typed(), "for Ada");
        // The old Enter does not send the next recording.
        desktop.press(MIC, "");
        desktop.finish("again");
        desktop.frame();
        assert_eq!(desktop.typed(), "for Ada again");
        let sent = floor.take_commands();
        let is_prompt = |command: &Command| matches!(command, Command::Prompt { .. });
        assert!(!sent.iter().any(is_prompt), "{sent:?}");
    }
}

fn asks() -> MailForm {
    MailForm {
        body: "Which one?".into(),
        attach: Vec::new(),
        needs_answer: true,
    }
}

#[test]
fn a_reply_to_a_mail() {
    let floor = office();
    let mail = floor.mail(1, None, "Names", asks(), 43_200);
    floor.mail(2, None, "Colors", asks(), 43_100);
    let mut desktop = Desktop::new(std::slice::from_ref(&floor));
    desktop.open_mail();
    desktop.press("Reply", "");
    desktop.dictate();

    // Send stops the recording, and the reply goes after the last text.
    let count = || floor.view().mails.get(mail).unwrap().mail.messages.len();
    let before = count();
    desktop.press(MIC, "");
    desktop.press("Send", "");
    assert_eq!(count(), before);
    assert!(!desktop.offers("Send"));
    desktop.finish("and more");
    let view = floor.view();
    let messages = &view.mails.get(mail).unwrap().mail.messages;
    assert_eq!(messages.len(), before + 1);
    assert_eq!(messages.last().unwrap().body, "hello world again and more");

    // Another mail, the file browser, and the end of the window.
    desktop.press("Reply", "");
    desktop.loses(|desktop| desktop.press("Mail", "Colors"));
    desktop.press("Mail", "Names");
    desktop.settings.take_calls();
    desktop.press(MIC, "");
    desktop.press("Attach...", "");
    desktop.settings.say("behind the files");
    desktop.key(Key::KEY_ESCAPE);
    desktop.sees(&["behind the files"]);
    desktop.press("Preview", "");
    assert!(desktop.offers(REC));
    desktop.press("Cancel", "");
    assert_eq!(desktop.settings.take_calls(), CANCELED);
    desktop.press("Reply", "");
    desktop.escape_stops();
    desktop.close();
    assert!(!desktop.app.ui.microphone.is_active());
}

#[test]
fn a_new_mail() {
    let floor = office();
    let mut desktop = Desktop::new(std::slice::from_ref(&floor));
    desktop.open_mail();
    desktop.press("New mail", "");
    desktop.dictate();
    desktop.press("Cancel", "");

    // Without a subject, the recording is not enough. Without a text, it is.
    desktop.press("New mail", "");
    desktop.press(MIC, "");
    assert!(!desktop.offers("Send"));
    desktop.press("Subject", "");
    desktop.write("Clock");
    desktop.press("Send", "");
    assert!(floor.view().mails.mails.is_empty());
    desktop.settings.finish();
    desktop.frame();
    assert!(floor.view().mails.mails.is_empty() && !desktop.offers("Send"));
    desktop.press(MIC, "");
    desktop.press("Send", "");
    desktop.finish("It ticks.");
    let view = floor.view();
    let mail = &view.mails.mails[0].mail;
    let texts = (mail.subject.as_str(), mail.last().body.as_str());
    assert_eq!(texts, ("Clock", "It ticks."));

    desktop.frame();
    desktop.press("New mail", "");
    desktop.loses(|desktop| desktop.press("Mail", "Clock"));
}

#[test]
fn a_ticket() {
    let floor = office();
    let mut desktop = Desktop::new(std::slice::from_ref(&floor));
    desktop.open_tickets();
    desktop.press("New ticket", "");
    desktop.dictate();
    // The microphone writes the description, so a title is still missing.
    desktop.press(MIC, "");
    assert!(!desktop.offers(CREATE));
    desktop.press("Title", "");
    desktop.write("Clock");
    desktop.press(CREATE, "");
    assert!(floor.view().tickets.tickets.is_empty());

    // An error keeps the form open.
    desktop.settings.say("too");
    desktop.settings.fail("The recorder stopped.");
    desktop.settings.finish();
    desktop.frame();
    desktop.sees(&["The recorder stopped.", "hello world again too"]);
    assert!(floor.view().tickets.tickets.is_empty());

    // Also silence.
    desktop.press(MIC, "");
    desktop.press(CREATE, "");
    desktop.settings.finish();
    desktop.frame();
    assert!(floor.view().tickets.tickets.is_empty() && desktop.offers(CREATE));

    desktop.loses(|desktop| desktop.press("Cancel", ""));
    desktop.press("New ticket", "");
    desktop.write("Clock");
    desktop.press(MIC, "");
    desktop.press(CREATE, "");
    desktop.finish("It ticks.");
    let view = floor.view();
    let ticket = &view.tickets.tickets[0].ticket;
    assert_eq!(
        (ticket.title.as_str(), ticket.body.as_str()),
        ("Clock", "It ticks.")
    );
}

#[test]
fn a_todo() {
    let floor = floor(1, PROJECT, &["Ada"]);
    let list = todos(&[
        (1, "Buy paint", Pending, None, None),
        (2, "Sweep", Pending, None, None),
    ]);
    floor.change(|view| view.todos = list.into());
    let text = |floor: &FakeFloor, title: &str| {
        let view = floor.view();
        let mut todos = view.todos.walk();
        let todo = todos.find(|todo| todo.record.title == title);
        todo.map(|todo| todo.record.description.clone())
    };
    let mut desktop = Desktop::new(std::slice::from_ref(&floor));
    desktop.open(&PropKind::Whiteboard);
    desktop.press("To-do", "Buy paint");
    desktop.press("Edit", "");
    desktop.dictate();
    // Save works also before the first text.
    desktop.press("Save", "");
    desktop.press("Edit", "");
    desktop.press(MIC, "");
    desktop.press("Save", "");
    desktop.finish("two cans");
    let saved = text(&floor, "Buy paint").unwrap();
    assert_eq!(saved, "hello world again two cans");

    // The form of the same to-do starts again.
    desktop.press("Edit", "");
    desktop.press(MIC, "");
    desktop.settings.say("no");
    desktop.frame();
    desktop.settings.take_calls();
    desktop.press("Cancel", "");
    assert_eq!(
        desktop.settings.take_calls(),
        [SettingsCall::CancelDictation]
    );
    assert!(!desktop.shows("two cans no"));
    desktop.press("Edit", "");
    desktop.loses(|desktop| desktop.press("To-do", "Sweep"));
    desktop.press("Edit", "");
    desktop.loses(|desktop| desktop.press("New to-do", ""));

    // Enter in the title is the same as Add.
    desktop.press(MIC, "");
    assert!(!desktop.offers("Add"));
    desktop.press("Title", "");
    desktop.write("Mop");
    desktop.key(Key::KEY_ENTER);
    assert_eq!(text(&floor, "Mop"), None);
    desktop.finish("twice");
    assert_eq!(text(&floor, "Mop").as_deref(), Some("twice"));
    desktop.press("Edit", "");
    desktop.escape_stops();
}

fn desktop_of_work(floor: &Arc<FakeFloor>) -> Desktop {
    let mut desktop = Desktop::new(std::slice::from_ref(floor));
    desktop.open_work();
    desktop
}

#[test]
fn a_comment_on_a_line() {
    let floor = ready();
    let mut desktop = desktop_of_work(&floor);
    desktop.press(LINE, "new 2");
    desktop.dictate();
    desktop.press(MIC, "");
    desktop.press("Add comment", "");
    assert!(work(&floor, 4).comments.is_empty());
    desktop.finish("now");
    desktop.frame();
    assert_eq!(work(&floor, 4).comments[0].text, "hello world again now");

    // Another line does not take the box while it records.
    desktop.press(LINE, "new 3");
    desktop.press(MIC, "");
    desktop.press(LINE, "new 2");
    desktop.settings.say("here");
    desktop.frame();
    // The box grows with the text, so all rows are visible.
    desktop.settings.say(&"more ".repeat(30));
    desktop.settings.say("end");
    desktop.frame();
    desktop.sees(&["here more", "end"]);
    // The approval asks, because the text is not saved.
    desktop.press("Approve", "");
    desktop.sees(&["Approve without the new comments?", "here"]);
    desktop.press("Cancel", "");
    desktop.press("Add comment", "");
    desktop.finish("");
    let comments = work(&floor, 4).comments;
    assert_eq!(
        (
            comments[1].text.starts_with("here more"),
            comments[1].place.line
        ),
        (true, 3)
    );

    desktop.press(LINE, "new 3");
    desktop.loses(|desktop| desktop.press("Changed file", "src/ui/clock.rs"));
    desktop.press("Changed file", "src/app.rs");
    let place = desktop.control(LINE, "new 3").unwrap();
    desktop.wheel(place.center(), -9.0);
    desktop.loses(|desktop| desktop.press("Send back...", ""));
}

/// The box is empty until the first text is there.
#[test]
fn escape_keeps_an_empty_box_that_records() {
    for (name, item) in [(LINE, "new 2"), ("Send back...", "")] {
        let floor = ready();
        let mut desktop = desktop_of_work(&floor);
        desktop.press(name, item);
        desktop.settings.take_calls();
        desktop.press(MIC, "");
        desktop.key(Key::KEY_ESCAPE);
        assert_eq!(desktop.settings.take_calls(), STOPPED, "{name}");
        desktop.finish("the words");
        desktop.sees(&["the words"]);
    }
}

/// The second Escape comes before the last text, and the whiteboard is behind the work.
#[test]
fn escape_waits_for_the_last_text_before_it_goes_back() {
    let floor = ready();
    let mut desktop = Desktop::new(std::slice::from_ref(&floor));
    desktop.open(&PropKind::Whiteboard);
    desktop.press("To-do", "Draw the clock");
    desktop.press("Show work", "");
    desktop.frame();
    desktop.press(LINE, "new 2");
    desktop.settings.take_calls();
    desktop.press(MIC, "");
    desktop.key(Key::KEY_ESCAPE);
    desktop.key(Key::KEY_ESCAPE);
    assert_eq!(desktop.settings.take_calls(), STOPPED);
    desktop.finish("the words");
    desktop.sees(&["the words"]);
    desktop.key(Key::KEY_ESCAPE);
    desktop.frame();
    assert!(desktop.app.computer().is_none() && desktop.app.prop().is_some());
}

#[test]
fn work_that_goes_back() {
    let floor = ready();
    let mut desktop = desktop_of_work(&floor);
    desktop.press("Send back...", "");
    desktop.dictate();
    desktop.loses(|desktop| desktop.press("To-dos", "Show the date"));
    desktop.press("To-dos", "Draw the clock");
    desktop.loses(|desktop| desktop.press("Cancel", ""));
    desktop.press("Send back...", "");
    desktop.loses(|desktop| desktop.press("Settings", ""));
    desktop.press("Work", "");
    desktop.press(MIC, "");
    desktop.press("Send back", "");
    assert_eq!(work(&floor, 4).state, WorkState::ReadyForReview);
    desktop.finish("Too small.");
    desktop.frame();
    let work = work(&floor, 4);
    assert_eq!(work.state, WorkState::InProgress);
}

#[test]
fn the_instructions_of_an_agent() {
    let floor = floor(1, PROJECT, &["Ada"]);
    let mut desktop = Desktop::new(std::slice::from_ref(&floor));
    desktop.key(Key::KEY_ONE);
    desktop.press("Settings", "");
    desktop.dictate();
    floor.take_commands();
    desktop.press(MIC, "");
    desktop.press("Save", "");
    assert!(floor.take_commands().is_empty());
    desktop.finish("now");
    let commands = floor.take_commands();
    let [Command::Edit { form, .. }] = commands.as_slice() else {
        panic!("{commands:?}");
    };
    assert!(
        form.initial_prompt.ends_with("hello world again now"),
        "{}",
        form.initial_prompt
    );
    desktop.loses(|desktop| desktop.press("Activity", ""));

    // A free desk, and a floor that the user leaves.
    desktop.key(Key::KEY_ESCAPE);
    desktop.key(Key::KEY_TWO);
    desktop.dictate();
    desktop.escape_stops();
}
