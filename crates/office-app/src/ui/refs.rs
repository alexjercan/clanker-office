//! References in a text, such as "ticket #2". A known one is a chip: it shows the state of its entry, a card
//! at the pointer, and its window after a click.

use std::ops::Range;

use office_core::api::FloorView;
use office_core::ids::{AgentId, FileId, JobId, MailId, TicketId, TodoId};
use office_core::job::{JobState, JobView};
use office_core::theme::ThemeColors;
use office_core::todo::TodoStatus;

use super::Ui;
use super::canvas::{Color, Rect};
use super::tooltip::Tooltip;

/// The control.
pub const REFERENCE: &str = "Reference";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Todo,
    Ticket,
    Mail,
    File,
    Job,
}

/// The words before a number, in the singular. Add an "s" for the plural.
const NOUNS: [(&str, Kind); 9] = [
    ("to-do", Kind::Todo),
    ("todo", Kind::Todo),
    ("task", Kind::Todo),
    ("ticket", Kind::Ticket),
    ("mail", Kind::Mail),
    ("email", Kind::Mail),
    ("file", Kind::File),
    ("printer", Kind::File),
    ("job", Kind::Job),
];
/// These have their own numbers, and no window.
const OTHER_NOUNS: &[&str] = &[
    "message",
    "comment",
    "agent",
    "desk",
    "floor",
    "question",
    "pr",
    "issue",
    "step",
    "option",
    "finding",
    "picture",
    "screenshot",
    "image",
    "point",
    "item",
    "element",
    "part",
    "phase",
    "test",
    "case",
    "line",
    "row",
    "page",
    "section",
    "chapter",
    "version",
    "commit",
    "bug",
    "error",
    "note",
    "example",
    "problem",
    "reason",
    "rule",
    "number",
];
const PRINTER: &str = "printer";
const RANGE_SIGNS: [&str; 5] = ["-", "\u{2013}", "\u{2014}", "to", "through"];
const LIST_SIGNS: [&str; 7] = [",", "/", "&", "and", "or", ", and", ", or"];

/// A number in a text that can be a reference.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Mention {
    pub kind: Kind,
    pub number: u32,
    /// The number, and the word before it if it belongs to this number.
    pub range: Range<usize>,
    /// The bytes of its word at the end of the text before.
    pub word: usize,
}

#[derive(Clone, Copy)]
struct Noun {
    /// `None` for a word with other numbers.
    kind: Option<Kind>,
    /// It is also for the next numbers of a list.
    is_plural: bool,
}

/// The noun at the end of a text, and its start.
fn last_noun(text: &str) -> Option<(Noun, usize)> {
    let is_part = |c: char| c.is_alphanumeric() || c == '-';
    let words = text.trim_end();
    if words.len() == text.len() {
        return None;
    }
    let start = words.trim_end_matches(is_part).len();
    let word = words[start..].to_lowercase();
    let find = |word: &str| {
        let known = NOUNS.iter().find(|(noun, _)| *noun == word);
        let known = known.map(|(_, kind)| Some(*kind));
        known.or_else(|| OTHER_NOUNS.contains(&word).then_some(None))
    };
    let singular = word.strip_suffix('s').and_then(find);
    let kind = find(&word).or(singular)?;
    let noun = Noun {
        kind,
        is_plural: singular.is_some(),
    };
    // "printer file" is one name.
    if kind == Some(Kind::File) {
        let before = words[..start].trim_end();
        let first = before.trim_end_matches(is_part).len();
        if before.len() < start && before[first..].eq_ignore_ascii_case(PRINTER) {
            return Some((noun, first));
        }
    }
    Some((noun, start))
}

/// Find the numbers in `text`. `before` is the text in front of it.
pub fn mentions(before: &str, text: &str) -> Vec<Mention> {
    let all = format!("{before}{text}");
    let mut found = Vec::new();
    // The noun of the last number, and the end of this number.
    let mut last: Option<(Noun, usize)> = None;
    for (at, _) in all.match_indices('#') {
        let digits = all[at + 1..].bytes().take_while(u8::is_ascii_digit).count();
        let end = at + 1 + digits;
        let joins = |c: char| c.is_alphanumeric() || c == '_';
        let Ok(number) = all[at + 1..end].parse::<u32>() else {
            continue;
        };
        if all[at + 1..].starts_with('0') || all[end..].starts_with(joins) {
            continue;
        }
        let gap = last.map(|(noun, end)| (noun, all[end..at].trim()));
        let listed = gap.filter(|(noun, sign)| {
            RANGE_SIGNS.contains(sign) || noun.is_plural && LIST_SIGNS.contains(sign)
        });
        let is_inside = |c: char| joins(c) || matches!(c, '#' | '/' | '&' | '=' | '.');
        let after_sign = gap.is_some_and(|(_, sign)| LIST_SIGNS.contains(&sign));
        if all[..at].ends_with(is_inside) && !after_sign {
            continue;
        }
        let own = last_noun(&all[..at]);
        let bare = Noun {
            kind: Some(Kind::Todo),
            is_plural: false,
        };
        let noun = own
            .map(|(noun, _)| noun)
            .or(listed.map(|(noun, _)| noun))
            .unwrap_or(bare);
        last = Some((noun, end));
        let start = own.map_or(at, |(_, start)| start);
        let word = before.len().saturating_sub(start);
        let start = if word > 0 { at } else { start };
        if let Some(kind) = noun.kind.filter(|_| at >= before.len()) {
            found.push(Mention {
                kind,
                number,
                range: start - before.len()..end - before.len(),
                word,
            });
        }
    }
    found
}

/// An entry of the floor.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Reference {
    Todo(TodoId),
    Ticket(TicketId),
    Mail(MailId),
    File(FileId),
    /// Each agent has its own numbers.
    Job(AgentId, JobId),
}

impl Reference {
    pub fn label(self) -> String {
        match self {
            Self::Todo(id) => format!("Todo #{id}"),
            Self::Ticket(id) => format!("Ticket #{id}"),
            Self::Mail(id) => format!("Mail #{id}"),
            Self::File(id) => format!("File #{id}"),
            Self::Job(_, id) => format!("Job #{id}"),
        }
    }
}

/// Gives the entry of a number, if it exists.
pub type Find<'a> = &'a dyn Fn(Kind, u32) -> Option<Reference>;

/// The entries that a text can name.
#[derive(Clone, Copy, Debug)]
pub struct Library<'a> {
    pub floor: &'a FloorView,
    /// The agent whose jobs the text means.
    pub agent: Option<AgentId>,
}

pub fn find_job(floor: &FloorView, agent: AgentId, job: JobId) -> Option<&JobView> {
    let mut jobs = floor.agent(agent)?.jobs.iter();
    jobs.find(|other| other.id == job)
}

impl Library<'_> {
    pub fn find(&self, kind: Kind, number: u32) -> Option<Reference> {
        let floor = self.floor;
        match kind {
            Kind::Todo => {
                let id = TodoId::new(number)?;
                floor.todos.get(id).map(|_| Reference::Todo(id))
            }
            Kind::Ticket => {
                let id = TicketId::new(number)?;
                floor.tickets.get(id).map(|_| Reference::Ticket(id))
            }
            Kind::Mail => {
                let id = MailId::new(number)?;
                floor.mails.get(id).map(|_| Reference::Mail(id))
            }
            Kind::File => {
                let id = FileId::new(number)?;
                floor.printer.get(id).map(|_| Reference::File(id))
            }
            Kind::Job => {
                let (agent, id) = (self.agent?, JobId::new(number)?);
                find_job(floor, agent, id).map(|_| Reference::Job(agent, id))
            }
        }
    }
}

/// What the color of a state says.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tone {
    Plain,
    Active,
    Good,
    Bad,
}

pub const fn todo_tone(status: TodoStatus) -> Tone {
    match status {
        TodoStatus::Pending | TodoStatus::Cancelled => Tone::Plain,
        TodoStatus::InProgress => Tone::Active,
        TodoStatus::Completed => Tone::Good,
        TodoStatus::Blocked => Tone::Bad,
    }
}

pub fn job_tone(job: &JobView) -> Tone {
    match job.state {
        state if state.is_active() => Tone::Active,
        JobState::Exited if job.exit_code == Some(0) => Tone::Good,
        JobState::Cancelled => Tone::Plain,
        _ => Tone::Bad,
    }
}

fn tone(floor: &FloorView, reference: Reference) -> Tone {
    match reference {
        Reference::Todo(id) => {
            let todo = floor.todos.get(id);
            todo.map_or(Tone::Plain, |todo| todo_tone(todo.record.status))
        }
        Reference::Job(agent, id) => find_job(floor, agent, id).map_or(Tone::Plain, job_tone),
        Reference::Ticket(_) | Reference::Mail(_) | Reference::File(_) => Tone::Plain,
    }
}

#[derive(Clone, Copy, Debug, Default)]
pub struct BoxColors {
    pub border: Color,
    pub fill: Color,
    pub text: Color,
}

/// The colors of the chips.
#[derive(Clone, Copy, Debug, Default)]
pub struct ChipColors {
    pub hovered: BoxColors,
    pub plain: BoxColors,
    pub active: BoxColors,
    pub good: BoxColors,
    pub bad: BoxColors,
}

impl ChipColors {
    pub const fn of(theme: &ThemeColors) -> Self {
        const fn colors(border: Color, fill: Color, text: Color) -> BoxColors {
            BoxColors { border, fill, text }
        }
        Self {
            hovered: colors(theme.border_active, theme.accent, theme.accent_text),
            plain: colors(theme.button_border, theme.button, theme.text),
            active: colors(theme.run_border, theme.run, theme.run_text),
            good: colors(theme.ok_border, theme.ok, theme.ok_text),
            bad: colors(theme.err_border, theme.err, theme.err_text),
        }
    }
}

impl Ui {
    /// Draw a chip, or its part in one row. `text` has one column less than the place.
    pub fn reference(
        &mut self,
        floor: &FloorView,
        reference: Reference,
        text: &str,
        place: Rect,
        is_selected: bool,
    ) {
        let inset = ((self.line - self.size) / 2) as f32;
        let area = Rect {
            y: place.y + inset,
            height: place.height - 2.0 * inset,
            ..place
        };
        let is_hovered = self.hovers(area);
        let colors = match tone(floor, reference) {
            _ if is_hovered => self.chips.hovered,
            Tone::Plain => self.chips.plain,
            Tone::Active => self.chips.active,
            Tone::Good => self.chips.good,
            Tone::Bad => self.chips.bad,
        };
        let (fill, color) = if is_selected {
            (self.field.selection_strong, self.field.selected_text)
        } else {
            (colors.fill, colors.text)
        };
        self.small_box(area, colors.border, fill);
        let used = super::columns(text);
        let x = place.x as i32 + (place.width as i32 - used * self.cell) / 2;
        self.text(text, x, place.y as i32, used, color);
        if is_hovered {
            self.card = Tooltip::reference(floor, &self.clock, &self.theme, reference);
        }
        if self.is_tapped(REFERENCE, &reference.label(), area) {
            self.follows = Some(reference);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The kind, the number and the text of each number.
    fn found(text: &str) -> Vec<(Kind, u32, &str)> {
        let found = mentions("", text).into_iter();
        found
            .map(|it| (it.kind, it.number, &text[it.range]))
            .collect()
    }

    #[test]
    fn a_word_gives_the_kind() {
        for (text, kind) in [
            ("to-do #7", Kind::Todo),
            ("Todo #7", Kind::Todo),
            ("TASK #7", Kind::Todo),
            ("Ticket #7", Kind::Ticket),
            ("mail #7", Kind::Mail),
            ("email #7", Kind::Mail),
            ("file #7", Kind::File),
            ("printer #7", Kind::File),
            ("Printer file #7", Kind::File),
            ("job #7", Kind::Job),
            ("#7", Kind::Todo),
        ] {
            assert_eq!(found(text), [(kind, 7, text)]);
            let sentence = format!("See ({text}).");
            assert_eq!(found(&sentence), [(kind, 7, text)]);
        }
        assert_eq!(found("Approved #34"), [(Kind::Todo, 34, "#34")]);
    }

    #[test]
    fn a_plural_word_is_for_a_list_and_each_word_for_a_range() {
        use Kind::{File, Ticket, Todo};
        assert_eq!(
            found("files #1, #2 and #3"),
            [(File, 1, "files #1"), (File, 2, "#2"), (File, 3, "#3")]
        );
        for text in ["file #5-#9", "files #5\u{2013}#9", "file #5 to #9"] {
            let found = found(text);
            assert_eq!(found.len(), 2, "{text}");
            assert!(found.iter().all(|it| it.0 == File), "{text}");
        }
        assert_eq!(
            found("I declined ticket #2, #33 is done"),
            [(Ticket, 2, "ticket #2"), (Todo, 33, "#33")]
        );
        assert_eq!(found("#33/#34"), [(Todo, 33, "#33"), (Todo, 34, "#34")]);
        assert_eq!(found("comments #1 and #2"), []);
    }

    #[test]
    fn other_numbers_are_no_references() {
        for text in [
            "#ffdd33",
            "#33ff00",
            "#0",
            "#007",
            "#99999999999",
            "# 7",
            "##7",
            "a#7",
            "docs/#7",
            "&#7",
            "message #7",
            "Comment #7",
            "agent #7",
            "desk #7",
            "PR #7",
            "issues #7",
            "step #7",
            "Finding #7",
            "screenshots #7",
            "Make [Element #5] red",
        ] {
            assert_eq!(found(text), [], "{text}");
        }
    }

    #[test]
    fn the_text_before_gives_the_word_too() {
        let job = Mention {
            kind: Kind::Job,
            number: 4,
            range: 0..2,
            word: 4,
        };
        assert_eq!(mentions("in job ", "#4"), [job]);
        assert_eq!(mentions("message ", "#4"), []);
        assert_eq!(mentions("a", "#4"), []);
    }
}
