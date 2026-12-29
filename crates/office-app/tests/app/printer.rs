//! The window of the printer.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use office_app::input::{Event, Key, Poll};
use office_app::preview::Pasted;
use office_app::ui::canvas::{Draw, Picture, Point, Rect};
use office_app::ui::prop::Page;
use office_core::api::{Command, FileChange, FloorApi};
use office_core::ids::FileId;
use office_core::printer::{FileOwner, NewFile, RETENTION_SECONDS};
use office_core::ticket::{AttachmentData, NewAttachment, TicketForm, TicketSource};
use office_sim::map::PropKind;
use serde_json::json;
use tempfile::TempDir;

use crate::common::FakeFloor;
use crate::desktop::{Desktop, FLOOR, PROJECT, floor};
use crate::scroll::first_number;

/// Each number has two digits.
const LINES: usize = 100;
const HOUR: i64 = 3600;

/// A floor with Ada and Bob, and a folder for the originals.
pub struct Files {
    folder: TempDir,
    pub floor: Arc<FakeFloor>,
}

impl Files {
    pub fn new() -> Self {
        Self {
            folder: tempfile::tempdir().unwrap(),
            floor: floor(1, PROJECT, &["Ada", "Bob"]),
        }
    }

    fn path(&self, name: &str) -> PathBuf {
        self.folder.path().join(name)
    }

    /// An agent presents a file with this content.
    pub fn present(&self, agent: u32, name: &str, content: impl AsRef<[u8]>, at: i64) -> FileId {
        fs::write(self.path(name), content).unwrap();
        self.floor.present(agent, &self.path(name), at)
    }

    pub fn picture(&self, agent: u32, name: &str, (width, height): (u32, u32), at: i64) -> FileId {
        let picture = image::RgbImage::from_pixel(width, height, image::Rgb([200, 90, 40]));
        picture.save(self.path(name)).unwrap();
        self.floor.present(agent, &self.path(name), at)
    }

    pub fn ticket(&self, title: &str, files: &[FileId]) {
        let attach = |(i, file): (usize, &FileId)| NewAttachment {
            name: format!("file-{i}"),
            data: AttachmentData::Printer(*file),
        };
        let form = TicketForm {
            title: title.into(),
            attach: files.iter().enumerate().map(attach).collect(),
            ..TicketForm::default()
        };
        self.floor.save(None, form, TicketSource::user()).unwrap();
    }

    pub fn desktop(&self) -> Desktop {
        Desktop::new(std::slice::from_ref(&self.floor))
    }
}

impl Desktop {
    /// Another thread reads the file.
    pub fn until(&mut self, label: &str, check: impl Fn(&Self) -> bool) {
        for _ in 0..1000 {
            self.wait(0.1);
            if check(self) {
                return;
            }
            std::thread::sleep(std::time::Duration::from_millis(2));
        }
        panic!("{label}:\n{}", self.text());
    }

    pub fn settle(&mut self) {
        self.until("the file is there", |desktop| !desktop.app.is_loading());
    }

    pub fn open_printer(&mut self) {
        self.open(&PropKind::Printer);
        assert!(matches!(self.app.prop().unwrap().page(), Page::Printer));
        self.settle();
    }

    pub fn show_file(&mut self, name: &str) {
        self.press("File", name);
        self.settle();
    }

    /// The place of the picture in the window.
    fn picture_area(&self) -> Rect {
        let mut commands = self.app.ui.canvas.commands.iter();
        let area = commands.find_map(|command| match command {
            Draw::Image {
                picture: Picture::Pixels(_),
                target,
                ..
            } => Some(*target),
            _ => None,
        });
        area.expect("a picture")
    }

    /// The size of the picture in the window.
    fn picture(&self) -> Option<(f32, f32)> {
        let mut commands = self.app.ui.canvas.commands.iter();
        commands.find_map(|command| match command {
            Draw::Image {
                picture: Picture::Pixels(_),
                source,
                ..
            } => Some((source.width, source.height)),
            _ => None,
        })
    }
}

#[test]
fn the_newest_file_comes_first() {
    let files = Files::new();
    let mut desktop = files.desktop();
    // The first day has no yesterday.
    desktop.now += 10 * RETENTION_SECONDS;
    let now = desktop.now;
    desktop.point(desktop.prop(&PropKind::Printer));
    desktop.sees(&["Printer"]);
    assert!(!desktop.shows("Click"));
    desktop.open_printer();
    desktop.sees(&["The printer is empty."]);
    files.present(1, "report.md", "# Report\n\n- One `test`\n", now - 30);
    files.picture(1, "picture.png", (120, 80), now - 20);
    files.present(1, "report.md", "# Report\n\n- One `test`\n", now - 15);
    files.present(2, "table.csv", "a,b\n1,2\n", now - 26 * HOUR);
    desktop.settle();
    // The same file of the same agent is there once.
    assert_eq!(
        desktop.items("File"),
        ["report.md", "picture.png", "table.csv"]
    );
    desktop.sees(&[
        "From  Ada, today 11:59",
        "Size  23 B",
        "Until tomorrow 11:59",
    ]);
    // Markdown shows as a document.
    desktop.sees(&["- One test"]);
    assert!(!desktop.shows("# Report") && desktop.picture().is_none());
    desktop.show_file("picture.png");
    assert_eq!(desktop.picture(), Some((120.0, 80.0)));
    desktop.sees(&["Size  120 x 80, "]);
    desktop.key(Key::KEY_DOWN);
    desktop.settle();
    desktop.sees(&["From  Bob, yesterday 10:00", "a,b"]);
    assert_eq!(desktop.message(), "");

    // The window opens at the newest file again.
    desktop.close();
    desktop.open_printer();
    desktop.sees(&["- One test"]);
}

#[test]
fn a_used_file_stays_and_shows_its_tickets() {
    let files = Files::new();
    let mut desktop = files.desktop();
    let id = files.present(1, "notes.txt", "Some notes", desktop.now);
    files.ticket("First", &[id]);
    files.ticket("Second", &[id]);
    desktop.open_printer();
    desktop.sees(&["#2", "Used in #1 First, #2 Second"]);
    assert!(!desktop.offers("Delete...") && !desktop.offers("Keep") && !desktop.shows("Until"));
    desktop.press("Used in", "#1");
    assert!(matches!(desktop.app.prop().unwrap().page(), Page::Tickets));
    desktop.sees(&["#1 First"]);

    // More tickets scroll.
    for i in 3..30 {
        files.ticket(&format!("A longer title of ticket {i}"), &[id]);
    }
    desktop.key(Key::KEY_ESCAPE);
    let shown = desktop.items("Used in").len();
    assert!((3..10).contains(&shown), "{shown}");
    let place = desktop.control("Used in", "#1").unwrap();
    desktop.wheel(place.center(), -40.0);
    assert!(desktop.items("Used in").contains(&"#29"));
}

#[test]
fn a_dangling_file_goes_after_a_question_and_stays_with_keep() {
    let files = Files::new();
    let mut desktop = files.desktop();
    let now = desktop.now;
    let ids = ["a.txt", "b.txt", "c.txt"].map(|name| files.present(1, name, name, now));
    desktop.open_printer();
    desktop.show_file("b.txt");
    desktop.press("Delete...", "");
    desktop.sees(&["Delete b.txt?"]);
    assert!(!desktop.offers("Keep") && !desktop.offers("Open"));
    // Escape answers the question first.
    desktop.key(Key::KEY_ESCAPE);
    assert!(desktop.has_window() && desktop.offers("Keep"));
    desktop.press("Delete...", "");
    desktop.press("Cancel", "");
    assert_eq!(files.floor.take_commands(), []);

    desktop.press("Keep", "");
    assert!(!desktop.shows("Until"));
    desktop.press("Keep", "");
    desktop.sees(&["Until tomorrow 12:00"]);
    let keep = |kept| Command::File(FileChange::Keep { file: ids[1], kept });
    assert_eq!(files.floor.take_commands(), [keep(true), keep(false)]);

    files.floor.fail_next("No space.");
    desktop.press("Delete...", "");
    desktop.press("Yes, delete", "");
    assert_eq!(desktop.message(), "No space.");
    desktop.press("Yes, delete", "");
    assert_eq!(desktop.items("File"), ["c.txt", "a.txt"]);
    assert_eq!(desktop.message(), "");
    // The next file of the list.
    desktop.settle();
    desktop.press("Copy path", "");
    let path = files.floor.copy(ids[0]);
    assert_eq!(desktop.copied.as_deref(), path.to_str());
    assert_eq!(desktop.message(), "Copied the path.");

    // A file can go away while the window shows it.
    let change = FileChange::Delete { file: ids[0] };
    files.floor.execute(Command::File(change)).unwrap();
    desktop.frame();
    assert_eq!(
        desktop.message(),
        "This file is not in the printer any more."
    );
    assert_eq!(desktop.items("File"), ["c.txt"]);
}

#[test]
fn a_kept_file_has_no_end() {
    let files = Files::new();
    let mut desktop = files.desktop();
    let id = files.present(1, "a.txt", "a", desktop.now);
    let end = |files: &Files| {
        files
            .floor
            .view()
            .printer
            .get(id)
            .unwrap()
            .file
            .expires_at()
    };
    assert_eq!(end(&files), Some(desktop.now + RETENTION_SECONDS));
    desktop.open_printer();
    let color = |desktop: &Desktop| {
        let keep = desktop.control("Keep", "").unwrap();
        desktop.is_filled(keep, desktop.app.ui.theme.primary)
    };
    assert!(!color(&desktop));
    desktop.press("Keep", "");
    desktop.point(FLOOR);
    assert!(color(&desktop));
    assert_eq!(end(&files), None);
}

#[test]
fn the_user_adds_files_with_a_drop_and_a_paste() {
    let files = Files::new();
    let mut desktop = files.desktop();
    files.present(1, "old.txt", "old", desktop.now - 60);
    desktop.open_printer();
    fs::write(files.path("one.txt"), "One").unwrap();
    fs::write(files.path("two.txt"), "Two").unwrap();
    let drop = |desktop: &mut Desktop, names: &[&str]| {
        desktop.app.ui.input.add(Poll {
            mouse: FLOOR,
            files: names.iter().map(|name| files.path(name)).collect(),
            ..Poll::default()
        });
        desktop.frame();
        desktop.settle();
    };
    drop(&mut desktop, &["one.txt", "two.txt"]);
    assert_eq!(desktop.items("File"), ["two.txt", "one.txt", "old.txt"]);
    desktop.sees(&["From  You, today 12:00", "Two"]);
    assert!(desktop.app.ui.takes_images);
    desktop.app.ui.pasted = Some(Pasted::new(40, 20, vec![0x60; 40 * 20 * 4]).unwrap());
    desktop.frame();
    desktop.settle();
    assert_eq!(desktop.items("File")[0], "image.png");
    assert_eq!(desktop.picture(), Some((40.0, 20.0)));

    drop(&mut desktop, &["missing.txt"]);
    let message = desktop.message().to_owned();
    assert!(
        message.starts_with("The printer could not take missing.txt: "),
        "{message}"
    );
    assert_eq!(desktop.items("File").len(), 4);
}

#[test]
fn a_file_opens_in_another_program_unless_it_is_gone() {
    let files = Files::new();
    let mut desktop = files.desktop();
    let id = files.present(1, "notes.txt", "Some notes", desktop.now);
    let copy = files.floor.copy(id);
    // The printer does not need the original.
    fs::remove_file(files.path("notes.txt")).unwrap();
    desktop.open_printer();
    desktop.sees(&["Some notes"]);
    desktop.press("Open", "");
    assert_eq!(desktop.opened.take(), Some(copy.clone()));

    fs::remove_file(&copy).unwrap();
    desktop.until("the file is gone", |desktop| !desktop.shows("Some notes"));
    desktop.sees(&["Size  not readable", "File missing or inaccessible."]);
    if desktop.offers("Open") {
        desktop.press("Open", "");
    }
    assert_eq!(desktop.opened, None, "a file that is gone has no Open");
    assert_eq!(desktop.items("File"), ["notes.txt"]);
}

pub const VIEW_IMAGE: &str = "View image";
/// The large image has this button, and the page of the printer does not.
pub const TO_PRINTER: &str = "< Printer";

#[test]
fn an_image_covers_the_window_and_goes_back_to_the_printer() {
    let files = Files::new();
    let mut desktop = files.desktop();
    let now = desktop.now;
    files.present(1, "page.html", "<p>Hello</p>", now - 1);
    files.picture(1, "shot.png", (300, 200), now);
    desktop.open_printer();
    assert!(!desktop.offers("Open") && !desktop.offers(TO_PRINTER));
    let ends: [fn(&mut Desktop); 3] = [
        |desktop| desktop.press(TO_PRINTER, ""),
        |desktop| desktop.key(Key::KEY_ESCAPE),
        |desktop| {
            desktop.app.ui.input.push(Event::Back);
            desktop.frame();
        },
    ];
    for (opens, end) in [VIEW_IMAGE, "Image", VIEW_IMAGE].into_iter().zip(ends) {
        desktop.press(opens, "");
        assert!(desktop.offers(TO_PRINTER) && !desktop.offers("File"));
        desktop.sees(&["shot.png", "100%"]);
        end(&mut desktop);
        assert!(desktop.has_window() && !desktop.offers(TO_PRINTER));
        assert!(desktop.offers(VIEW_IMAGE) && desktop.offers("File"));
    }
    assert_eq!(desktop.opened, None);
    // X closes both. The printer then opens with its list.
    desktop.press(VIEW_IMAGE, "");
    desktop.press("X", "");
    assert!(!desktop.has_window());
    desktop.open_printer();
    assert!(desktop.offers("File"));

    desktop.show_file("page.html");
    assert!(!desktop.offers(VIEW_IMAGE));
    desktop.press("Open", "");
    assert!(desktop.opened.is_some());
}

#[test]
fn an_image_zooms_and_moves() {
    let files = Files::new();
    let mut desktop = files.desktop();
    desktop.size = (960, 512);
    files.picture(1, "shot.png", (3000, 1500), desktop.now);
    desktop.open_printer();
    desktop.press(VIEW_IMAGE, "");
    desktop.settle();
    let fit = desktop.picture_area();
    assert!(fit.width > 800.0 && fit.width < 960.0, "{fit:?}");
    // The pixels of the preview are enough for this size.
    assert_eq!(desktop.picture(), Some((1280.0, 640.0)));

    desktop.press("+", "");
    let larger = desktop.picture_area();
    assert!((larger.width / fit.width - 1.25).abs() < 0.01, "{larger:?}");
    desktop.press("-", "");
    assert_eq!(desktop.picture_area(), fit);
    desktop.write("+");
    assert_eq!(desktop.picture_area(), larger);
    desktop.write("0");
    assert_eq!(desktop.picture_area(), fit);

    // All pixels of the file are there.
    desktop.press("1:1", "");
    desktop.sees(&["100%"]);
    assert_eq!(desktop.picture(), Some((3000.0, 1500.0)));
    let before = desktop.picture_area();
    assert_eq!(before.width, 3000.0);
    let center = Point::new(480.0, 250.0);
    desktop.hold(center);
    desktop.drag_to(Point::new(450.0, 270.0));
    let after = desktop.picture_area();
    assert_eq!((after.x - before.x, after.y - before.y), (-30.0, 20.0));
    desktop.drag_to(Point::new(5000.0, 5000.0));
    let edge = desktop.picture_area();
    assert!(edge.x > 0.0 && edge.x < 60.0 && edge.y < 100.0, "{edge:?}");
    desktop.point(center);
    assert_eq!(desktop.picture_area(), edge, "the drag is over");

    // The place at the pointer stays.
    desktop.wheel(center, 1.0);
    let zoomed = desktop.picture_area();
    let part = |area: Rect| (center.x - area.x) / area.width;
    assert_eq!(zoomed.width, 3750.0);
    assert!((part(zoomed) - part(edge)).abs() < 0.001);
    desktop.wheel(center, 40.0);
    desktop.sees(&["800%"]);
    assert!(!desktop.offers("+"));
    desktop.press("Fit", "");
    assert_eq!(desktop.picture_area(), fit);
    // A smaller window has a smaller image.
    desktop.size = (640, 360);
    desktop.frame();
    assert!(desktop.picture_area().width < 640.0);
}

#[test]
fn a_large_image_closes_if_its_file_goes() {
    let files = Files::new();
    let mut desktop = files.desktop();
    let now = desktop.now;
    files.present(1, "notes.txt", "Some notes", now - 1);
    let id = files.picture(1, "shot.png", (300, 200), now);
    desktop.open_printer();
    desktop.press(VIEW_IMAGE, "");
    files
        .floor
        .execute(Command::File(FileChange::Delete { file: id }))
        .unwrap();
    desktop.frame();
    assert!(desktop.has_window() && !desktop.offers(TO_PRINTER));
    assert_eq!(desktop.items("File"), ["notes.txt"]);
    assert_eq!(
        desktop.message(),
        "This file is not in the printer any more."
    );

    // The copy on the disk can go, too.
    let id = files.picture(1, "other.png", (300, 200), now);
    desktop.settle();
    desktop.show_file("other.png");
    desktop.press(VIEW_IMAGE, "");
    fs::remove_file(files.floor.copy(id)).unwrap();
    desktop.until("the image closes", |desktop| !desktop.offers(TO_PRINTER));
    desktop.sees(&["File missing or inaccessible."]);
}

#[test]
fn a_file_in_the_chat_opens_its_copy() {
    let files = Files::new();
    let mut desktop = files.desktop();
    let original = files.path("notes.txt");
    let id = files.present(1, "notes.txt", "Some notes", desktop.now);
    let record = |file: u32| json!({"type": "attach", "paths": [original], "files": [file]});
    files.floor.set_transcript(1, &[record(id.get())]);
    desktop.key(Key::KEY_ONE);
    desktop.settle();
    desktop.press("Open", "");
    assert_eq!(desktop.opened.take(), Some(files.floor.copy(id)));
    // The printer does not have it any more.
    files.floor.set_transcript(1, &[record(9)]);
    desktop.frame();
    desktop.press("Open", "");
    assert_eq!(desktop.opened.take(), Some(original.clone()));
}

#[test]
fn a_file_of_the_browser_names_it() {
    let files = Files::new();
    let mut desktop = files.desktop();
    let new = NewFile::from_path(Path::new(env!("CARGO_MANIFEST_DIR")).join("Cargo.toml"));
    let floor = &files.floor;
    floor
        .store(&new, FileOwner::Source("Browser".into()), desktop.now)
        .unwrap();
    desktop.open_printer();
    desktop.sees(&["From  Browser, today 12:00", "[package]"]);
}

#[test]
fn a_file_of_a_game_names_it() {
    let files = Files::new();
    let mut desktop = files.desktop();
    let new = NewFile::from_path(Path::new(env!("CARGO_MANIFEST_DIR")).join("Cargo.toml"));
    let floor = &files.floor;
    floor
        .store(&new, FileOwner::Source("Game".into()), desktop.now)
        .unwrap();
    desktop.open_printer();
    desktop.sees(&["From  Game, today 12:00", "[package]"]);
}

#[test]
fn the_bar_of_the_preview_follows_the_pointer() {
    let files = Files::new();
    let text: String = (0..LINES).map(|i| format!("Line {i:02}\n")).collect();
    let mut desktop = files.desktop();
    files.present(1, "report.txt", &text, desktop.now);
    desktop.open_printer();
    let view = desktop.control("Preview", "").unwrap();
    let row = |desktop: &Desktop| first_number(desktop, view).expect("the text is there");
    let bar = view.right() - 5.0;
    let middle = view.center().y;
    desktop.hold(Point::new(bar, view.y + 6.0));
    assert_eq!(row(&desktop), 0);
    desktop.drag_to(Point::new(bar, middle));
    let half = row(&desktop);
    assert!(half > 25, "{half}");
    // The drag goes on outside the window.
    desktop.drag_to(Point::new(5.0, desktop.size.1 as f32 - 7.0));
    let last = row(&desktop);
    assert!(last > half + half / 2, "{half} {last}");
    desktop.drag_to(Point::new(5.0, 5.0));
    assert_eq!(row(&desktop), 0);
    desktop.point(Point::new(bar, middle));
    assert_eq!(row(&desktop), 0, "no drag after the release");
    assert!(desktop.has_window());
    // A click on the track jumps there.
    desktop.click_at(Point::new(bar, view.bottom() - 4.0));
    assert_eq!(row(&desktop), last);
    desktop.wheel(Point::new(bar, middle), 1.0);
    let row = row(&desktop);
    assert!(0 < row && row < last);
}
