//! A drag of each scrollbar.

use office_app::input::Key;
use office_app::ui::canvas::{Draw, Point, Rect};
use office_core::api::SettingsApi;
use office_core::floor::PresentedFile;
use office_core::harness::Harness;
use office_core::ids::QuestionId;
use office_core::models::Model;
use office_core::question::{Question, QuestionItem};
use office_core::todo::{TodoChange, TodoFields};
use office_sim::map::PropKind;
use serde_json::Value;

use crate::common::user;
use crate::desktop::{CELL, Desktop, ELEVATOR, HELD, PROJECT, alpha, floor};

/// More rows than each list shows.
const COUNT: usize = 30;
/// From the end of the rows to the middle of their bar.
const BESIDE: f32 = 5.0;
const DETACH: &str = "\u{d7} Detach";
/// From the end of a field to the middle of its bar.
const INSIDE: f32 = 4.0;

/// The first number with two digits in the text of an area.
fn first_number(desktop: &Desktop, area: Rect) -> Option<usize> {
    let commands = desktop.app.ui.canvas.commands.iter();
    let digits: Vec<(usize, Point)> = commands
        .filter_map(|command| match command {
            Draw::Glyph { glyph, at, .. } => Some((glyph.to_digit(10)? as usize, *at)),
            _ => None,
        })
        .filter(|(_, at)| area.contains(Point::new(at.x, at.y + CELL)))
        .collect();
    let pairs = digits.windows(2).filter(|pair| {
        let (a, b) = (pair[0].1, pair[1].1);
        a.y == b.y && (b.x - a.x - CELL).abs() < 1.0
    });
    let first = pairs.min_by(|a, b| a[0].1.y.total_cmp(&b[0].1.y))?;
    Some(first[0].0 * 10 + first[1].0)
}

/// Drag the bar of an area. `position` is 0 at the start and grows to the end.
fn drag(desktop: &mut Desktop, name: &str, area: Rect, x: f32, position: impl Fn(&Desktop) -> i32) {
    let (top, bottom) = (area.y, area.bottom());
    desktop.hold(Point::new(x, top + 3.0));
    assert_eq!(position(desktop), 0, "{name}: start");
    // The drag goes on beside the bar.
    desktop.drag_to(Point::new(x - 60.0, top + area.height / 4.0));
    let half = position(desktop);
    assert!(half > 0, "{name}: middle");
    desktop.drag_to(Point::new(x - 60.0, bottom + 30.0));
    let last = position(desktop);
    assert!(last > half, "{name}: end {last}, middle {half}");
    desktop.point(Point::new(x, top + area.height / 2.0));
    assert_eq!(position(desktop), last, "{name}: no drag after the release");
    // A click on the track jumps there.
    desktop.click_at(Point::new(x, top + 3.0));
    assert_eq!(position(desktop), 0, "{name}: click on the track");
}

/// Drag the bar beside a list. The names of the rows have numbers.
/// The bar is beside the control `edge`, which is in each row.
fn drag_rows(desktop: &mut Desktop, name: &str, edge: &str) {
    let rows: Vec<Rect> = desktop
        .items(name)
        .iter()
        .map(|item| desktop.control(name, item).unwrap())
        .collect();
    assert!(rows.len() > 1 && rows.len() < COUNT, "{name}: {rows:?}");
    let (first, last) = (rows[0], rows[rows.len() - 1]);
    let area = Rect {
        height: last.bottom() - first.y,
        ..first
    };
    let edge = desktop.control(edge, "").unwrap().right();
    drag(desktop, name, area, edge + BESIDE, |desktop| {
        let item = desktop.items(name)[0].to_owned();
        let digits: String = item.chars().filter(char::is_ascii_digit).collect();
        digits.parse().unwrap()
    });
}

/// Drag the bar in a field. Its rows have numbers.
fn drag_text(desktop: &mut Desktop, name: &str, area: Rect) {
    drag(desktop, name, area, area.right() - INSIDE, |desktop| {
        first_number(desktop, area).map_or(COUNT as i32, |number| number as i32)
    });
}

fn lines(word: &str) -> String {
    let lines: Vec<String> = (0..COUNT).map(|i| format!("{word} {i:02}")).collect();
    lines.join("\n")
}

#[test]
fn the_form_for_a_new_agent() {
    let mut desktop = Desktop::new(&[floor(1, PROJECT, &[])]);
    let skills: Vec<String> = (0..COUNT).map(|i| format!("skill-{i:02}")).collect();
    let skills: Vec<&str> = skills.iter().map(String::as_str).collect();
    desktop.settings.set_skills(&skills);
    let mut models = (*desktop.settings.models()).clone();
    for harness in Harness::ALL {
        for model in models.models(harness).to_vec() {
            models.remove(harness, &model.id);
        }
        for i in 0..COUNT {
            let model = Model {
                id: format!("test/model-{i:02}"),
                label: format!("Model {i:02}"),
            };
            models.add(harness, model).unwrap();
        }
    }
    desktop.settings.set_models(models);
    desktop.key(Key::KEY_TWO);
    desktop.press("Model", "");
    drag_rows(&mut desktop, "Choice", "Choice");
    desktop.key(Key::KEY_ESCAPE);
    drag_rows(&mut desktop, "Skill", "Skill");

    desktop.press("Instructions", "");
    for line in lines("line").lines() {
        desktop.write(line);
        desktop.key(Key::KEY_ENTER);
    }
    let area = desktop.control("Instructions", "").unwrap();
    drag_text(&mut desktop, "Instructions", area);
    desktop.key_with(Key::KEY_A, HELD);
    desktop.key(Key::KEY_BACKSPACE);

    // A small window scrolls the whole form.
    desktop.size = (640, 388);
    desktop.frame();
    let top = |desktop: &Desktop| desktop.control("Instructions", "").unwrap().y;
    let start = top(&desktop);
    let form = Rect::at(26, 82, 588, 220);
    drag(&mut desktop, "form", form, form.right() - 2.0, |desktop| {
        (start - top(desktop)) as i32
    });
}

#[test]
fn the_computer() {
    let floor = alpha();
    let records: Vec<Value> = (0..COUNT)
        .map(|i| user(&format!("Message {i:02}")))
        .collect();
    floor.set_transcript(1, &records);
    floor.set_draft(1, &lines("line"));
    let mut desktop = Desktop::new(std::slice::from_ref(&floor));
    desktop.key(Key::KEY_ONE);
    // The places of the bars in the computer of a window with 960x512 pixels.
    let conversation = Rect::at(138, 119, 680, 203);
    drag_text(&mut desktop, "conversation", conversation);
    drag_text(&mut desktop, "message", Rect::at(138, 335, 604, 125));

    let items = vec![QuestionItem {
        text: lines("Wall"),
        options: vec!["North".into(), "South".into()],
        allow_multiple: false,
        allow_freeform: false,
    }];
    let id = QuestionId::new(1).unwrap();
    floor.change_agent(1, |agent| {
        agent.question = Some(Question { id, items });
        agent.summary.waiting = true;
    });
    desktop.frame();
    drag_text(&mut desktop, "question", Rect::at(138, 208, 684, 142));
}

#[test]
fn the_lists_of_the_office() {
    let floor = alpha();
    for i in 0..COUNT {
        let fields = TodoFields {
            title: Some(format!("Task {i:02}")),
            ..TodoFields::default()
        };
        let change = TodoChange::Create {
            fields,
            parent: None,
            created_by: None,
        };
        floor.change_todos(change).unwrap();
    }
    let files = (0..COUNT).map(|i| PresentedFile {
        path: format!("/projects/alpha/file-{i:02}.txt").into(),
        at: -(i as i64),
    });
    floor.change_agent(1, |agent| agent.files = files.collect());
    let mut desktop = Desktop::new(std::slice::from_ref(&floor));
    desktop.open(&PropKind::Whiteboard);
    drag_rows(&mut desktop, "To-do", "To-do");
    desktop.key(Key::KEY_ESCAPE);

    desktop.open(&PropKind::Printer);
    drag_rows(&mut desktop, "File", DETACH);
    desktop.press("Copy path", "");
    let first = "/projects/alpha/file-00.txt";
    assert_eq!(
        desktop.copied.as_deref(),
        Some(first),
        "a drag selects no row"
    );

    // The open project has no number and is the first row.
    let recent = |desktop: &Desktop| {
        let digits: String = desktop.items("Recent")[0]
            .chars()
            .filter(char::is_ascii_digit)
            .collect();
        digits.parse().unwrap_or(0)
    };
    desktop.key(Key::KEY_ESCAPE);
    for i in 1..COUNT as u32 {
        let path = format!("/projects/team-{i:02}");
        desktop.office.add_closed(COUNT as u32 + 1 - i, &path);
    }
    desktop.click_at(ELEVATOR);
    let rows = desktop.items("Recent");
    let (first, last) = (rows[0].to_owned(), rows[rows.len() - 1].to_owned());
    let first = desktop.control("Recent", &first).unwrap();
    let last = desktop.control("Recent", &last).unwrap();
    let area = Rect {
        height: last.bottom() - first.y,
        ..first
    };
    drag(&mut desktop, "Recent", area, first.right() + BESIDE, recent);
}
