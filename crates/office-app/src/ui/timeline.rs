//! The history of a to-do: who did what and when, with a chip for each entry that still exists.

use office_core::api::FloorView;
use office_core::todo::{TodoEvent, TodoEventKind};

use super::canvas::Rect;
use super::clock::TimeFormat;
use super::controls::Scroll;
use super::refs::Reference;
use super::{Ui, columns};

/// The control.
pub const TIMELINE: &str = "To-do history";
const EMPTY: &str = "No history yet.";
/// "Dec 28" and a space.
const TIME_COLUMNS: i32 = 8;

/// What an event says before its chip.
struct Sentence {
    text: String,
    chip: Option<Reference>,
}

fn exists(floor: &FloorView, reference: Reference) -> bool {
    match reference {
        Reference::Ticket(id) => floor.tickets.get(id).is_some(),
        Reference::Mail(id) => floor.mails.get(id).is_some(),
        Reference::File(id) => floor.printer.get(id).is_some(),
        Reference::Todo(id) => floor.todos.get(id).is_some(),
        Reference::Job(..) => false,
    }
}

fn sentence(floor: &FloorView, event: &TodoEvent) -> Sentence {
    let who = event.author.label();
    // The name of an entry stands in for its chip after the entry is gone.
    let with = |action: &str, reference: Reference, name: &str| {
        let is_known = exists(floor, reference);
        let text = if is_known {
            format!("{who} {action}")
        } else {
            let text = format!("{who} {action} {} {name}", reference.label());
            text.trim_end().to_owned()
        };
        Sentence {
            text,
            chip: is_known.then_some(reference),
        }
    };
    let action = match &event.kind {
        TodoEventKind::TicketLinked { ticket } => {
            return with("linked it to", Reference::Ticket(*ticket), "");
        }
        TodoEventKind::FileAttached { attachment } => {
            return with("added", Reference::File(attachment.file), &attachment.name);
        }
        TodoEventKind::FileDetached { attachment } => {
            return with(
                "removed",
                Reference::File(attachment.file),
                &attachment.name,
            );
        }
        TodoEventKind::MailSent { mail, subject } => {
            return with("sent", Reference::Mail(*mail), subject);
        }
        TodoEventKind::Created => "created it".to_owned(),
        TodoEventKind::StatusChanged { to, .. } => format!("set it to {}", to.label()),
        TodoEventKind::PriorityChanged { to, .. } => {
            format!("set the priority to {}", to.label())
        }
        TodoEventKind::AssignmentChanged { from, to } => match (from, to) {
            (_, Some(to)) if event.author.agent() == Some(to.id) => "took it".to_owned(),
            (_, Some(to)) => format!("gave it to {}", to.name),
            (Some(from), None) if event.author.agent() == Some(from.id) => {
                "gave it back".to_owned()
            }
            (Some(from), None) => format!("took it from {}", from.name),
            (None, None) => "assigned it to nobody".to_owned(),
        },
        TodoEventKind::WorkStarted => "started the work".to_owned(),
        TodoEventKind::WorkSubmitted => "handed in the work".to_owned(),
        TodoEventKind::WorkSentBack => "sent back the work".to_owned(),
        TodoEventKind::WorkApproved => "approved the work".to_owned(),
    };
    Sentence {
        text: format!("{who} {action}"),
        chip: None,
    }
}

/// The place of the chip in the rows of its sentence: its row and its first column. The chip begins a new
/// row if the last one has no space.
fn chip_place(ui: &Ui, text: &str, chip: i32, width: i32) -> (i32, i32) {
    let rows = ui.text_rows(text, width);
    let last = rows.count as i32 - 1;
    let used = rows.glyphs.iter().filter(|glyph| glyph.row as i32 == last);
    let used = used.count() as i32 + 1;
    if (used + chip) * ui.cell <= width {
        (last, used)
    } else {
        (last + 1, 0)
    }
}

/// The oldest event comes first, and the end is visible until the user scrolls up.
pub fn draw(ui: &mut Ui, floor: &FloorView, events: &[TodoEvent], area: Rect, scroll: &mut Scroll) {
    let indent = TIME_COLUMNS * ui.cell;
    let width = ui.scroll_width(area) - indent;
    let rows: Vec<_> = events
        .iter()
        .map(|event| {
            let Sentence { text, chip } = sentence(floor, event);
            let chip = chip.map(|reference| {
                let label = reference.label();
                // Half a column on each side.
                let size = columns(&label) + 1;
                (reference, chip_place(ui, &text, size, width), size, label)
            });
            let count = ui.row_count(&text, width);
            let count = chip
                .as_ref()
                .map_or(count, |(_, (row, _), ..)| count.max(row + 1));
            (event.at, text, chip, count * ui.line)
        })
        .collect();
    let height = rows.iter().map(|(.., height)| height).sum();
    let view = ui.scroll_area(TIMELINE, area, height, true, scroll);
    let (muted, color) = (ui.theme.muted, ui.theme.text);
    if rows.is_empty() {
        let row = Rect {
            height: ui.line as f32,
            ..view
        };
        ui.label(EMPTY, row, muted);
    }
    let x = view.x as i32;
    let mut y = view.y as i32 - scroll.offset;
    for (at, text, chip, height) in rows {
        let top = y;
        y += height;
        if y <= view.y as i32 || top >= view.bottom() as i32 {
            continue;
        }
        let time = ui.clock.text(at, TimeFormat::Short);
        ui.text(&time, x, top, TIME_COLUMNS - 1, muted);
        ui.paragraph(&text, (x + indent, top), width, None, color);
        if let Some((reference, (row, column), size, label)) = chip {
            let place = Rect::at(
                x + indent + column * ui.cell,
                top + row * ui.line,
                size * ui.cell,
                ui.line,
            );
            ui.reference(floor, reference, &label, place, false);
        }
    }
    ui.end_scroll();
}
