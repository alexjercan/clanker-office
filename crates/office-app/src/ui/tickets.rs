//! The window of the Tickets machine: all tickets, one of them with its stages, and the editor for a new one.
use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;
use std::sync::mpsc::{Receiver, TryRecvError};

use office_core::api::{Command, FloorView, TicketChange};
use office_core::ids::{AgentId, TicketId, TodoId};
use office_core::mail::MailView;
use office_core::ticket::{
    BROWSER_SOURCE, StatusChange, Ticket, TicketHandler, TicketStatus, TicketView, TicketsView,
};
use office_core::todo::{Todo, TodoTree};
use office_core::transcript::{Record, RecordBody, TICKET_RECEIVED, ToolState};

use super::canvas::{Color, Rect};
use super::chain::Chain;
use super::clock::TimeFormat;
use super::composer::{Answer, Composer, Labels, Task};
use super::computer::Place;
use super::controls::{ButtonKind, ListState, Scroll};
use super::document::{ChipAction, ChipChange, Chips, Document, File, Paper};
use super::files::name_columns;
use super::mails::{self, REPLY};
use super::menu::Menu;
use super::microphone::{Field, Voice};
use super::prop::{Frame, Go, Message, agent_name, agents_by_desk};
use super::refs::Library;
use super::selection::TextId;
use super::todos::{self, take_row};
use super::{GAP, Ui, columns};
use crate::preview::Gallery;
use crate::tool::{Tool, is_noise};

const LIST_PERCENT: f32 = 47.0;
const LIST_LEADING: i32 = 7;
const MARK_COLUMNS: i32 = 4;
/// The least columns of the source.
const SOURCE_COLUMNS: i32 = 7;
const TIME_COLUMNS: i32 = 6;
/// In a lower space, the metadata scrolls with the text.
const LOW_ROWS: i32 = 10;

const HANDLER_COLUMNS: i32 = 22;
const TITLE_ROWS: usize = 2;
/// Between two rows of the steps and of the to-dos.
const ROW_LEADING: i32 = 4;
const INDENT_COLUMNS: i32 = 2;
/// Of the progress bar, without its border.
const BAR_HEIGHT: f32 = 4.0;
const MINUTE: i64 = 60;
const HOUR: i64 = 60 * MINUTE;

const NEW: &str = "New ticket";
const HIDE_DONE: &str = "Hide done";
const SHOW_DONE: &str = "Show done";
const GOES_TO: &str = "Goes to";
const TEAM_LEAD: &str = "Team lead";
const NOBODY: &str = "Nobody";
const EMPTY: &str = "No tickets.";
const ALL_HIDDEN: &str = "All tickets are done.";
const DELETED: &str = "Someone deleted this ticket.";
/// A row of the list.
const ROW: &str = "Ticket";
const FROM: &str = "From";
const URL: &str = "URL";
const PAGE: &str = "Page";
const TAKEN: &str = "Taken";
const WORKING: &str = "Working";
const WORKED: &str = "Worked";
const BODY: &str = "Ticket text";
const STEPS: &str = "Steps";
const TODOS: &str = "To-dos";
const REASON: &str = "Reason";
const NOW: &str = "now";
const LEFT: &str = "someone who left";
const NO_STEPS: &str = "The transcript does not have these steps any more.";
const EDIT: &str = "Edit";
const CREATE: &str = "Create ticket";
const SAVE: &str = "Save";
const TRY_AGAIN: &str = "Try again";
const SHOW_ON_WHITEBOARD: &str = "Show on whiteboard";
const REACHED_MARK: &str = "x ";
const NOT_SAVED: &str = "The ticket is not saved, because the office stopped the work.";
const STILL_SAVING: &str = "Wait until the ticket is saved.";

const fn mark(status: TicketStatus) -> &'static str {
    match status {
        TicketStatus::New => "[*]",
        TicketStatus::Planning => "[~]",
        TicketStatus::Planned => "[>]",
        TicketStatus::Done => "[x]",
        TicketStatus::Declined => "[-]",
        TicketStatus::NeedsYou => "[?]",
    }
}

const fn is_ended(status: TicketStatus) -> bool {
    matches!(status, TicketStatus::Done | TicketStatus::Declined)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Subject {
    Ticket(TicketId),
    /// `None` is a new ticket.
    Draft(Option<TicketId>),
}

#[derive(Debug, Default)]
struct Draft {
    composer: Composer,
    saving: Option<Receiver<Result<TicketId, String>>>,
}

/// What a ticket changes outside of its part of the window.
struct Effects<'a> {
    message: &'a mut Message,
    go: &'a mut Option<Go>,
}

/// One line of the work of the agent.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Step {
    at: Option<i64>,
    text: String,
    is_running: bool,
}

/// The time of one agent with one ticket.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Planning {
    ticket: TicketId,
    agent: AgentId,
    start: i64,
    /// `None` while the agent plans.
    end: Option<i64>,
}

#[derive(Debug, Default)]
struct Steps {
    planning: Option<Planning>,
    revision: Option<u64>,
    steps: Vec<Step>,
    scroll: Scroll,
}

/// What the window shows. It comes back when the user goes back to the window.
#[derive(Debug, Default)]
pub struct View {
    /// `None` until the first frame.
    subject: Option<Subject>,
    /// The tab of the user. `None` follows the status.
    stage: Option<TicketStatus>,
    list: ListState,
    hides_done: bool,
    chips: Chips,
    document: Document,
    gallery: Gallery,
    steps: Steps,
    /// The mail with the question, the reason or the report.
    chain: Chain,
    todos_scroll: Scroll,
}

impl View {
    pub fn ticket(&self) -> Option<TicketId> {
        match self.subject {
            Some(Subject::Ticket(id)) => Some(id),
            Some(Subject::Draft(_)) | None => None,
        }
    }
}

/// The state of the window. It stays when the window closes, so that no text gets lost.
#[derive(Debug, Default)]
pub struct Tickets {
    view: View,
    drafts: BTreeMap<Option<TicketId>, Draft>,
    confirms_delete: bool,
    menu: Option<Menu>,
    /// The last frame showed the files of the gallery, so they still load.
    shows_files: bool,
    shows_mail: bool,
}

/// The part of the history after the last start of the ticket.
fn attempt(ticket: &Ticket) -> &[StatusChange] {
    let history = &ticket.history;
    let is_new = |change: &StatusChange| change.status == TicketStatus::New;
    history
        .iter()
        .rposition(is_new)
        .map_or(history, |start| &history[start..])
}

/// The last change to a status in this attempt.
fn change_to(ticket: &Ticket, status: TicketStatus) -> Option<&StatusChange> {
    let mut changes = attempt(ticket).iter().rev();
    changes.find(|change| change.status == status)
}

fn planning(ticket: &Ticket) -> Option<Planning> {
    let changes = attempt(ticket);
    let is_planning = |change: &StatusChange| change.status == TicketStatus::Planning;
    let index = changes.iter().rposition(is_planning)?;
    Some(Planning {
        ticket: ticket.id,
        agent: changes[index].agent?,
        start: changes[index].at,
        end: changes.get(index + 1).map(|next| next.at),
    })
}

/// The tabs of a ticket, and the number of tabs that it reached.
fn stages(view: &TicketView) -> (Vec<TicketStatus>, usize) {
    const NORMAL: [TicketStatus; 4] = [
        TicketStatus::New,
        TicketStatus::Planning,
        TicketStatus::Planned,
        TicketStatus::Done,
    ];
    if let Some(index) = NORMAL.iter().position(|stage| *stage == view.status) {
        return (NORMAL.to_vec(), index + 1);
    }
    // The ticket stopped on its way. The tab for that comes after the last stage that it reached.
    let reached = |stage: &TicketStatus| {
        *stage == TicketStatus::New
            || (*stage != TicketStatus::Done && change_to(&view.ticket, *stage).is_some())
    };
    let mut stages: Vec<TicketStatus> = NORMAL.into_iter().filter(reached).collect();
    stages.push(view.status);
    let count = stages.len();
    (stages, count)
}

fn duration_text(seconds: i64) -> String {
    let count = |count: i64, unit: &str| {
        let end = if count == 1 { "" } else { "s" };
        format!("{count} {unit}{end}")
    };
    match seconds {
        ..MINUTE => "less than a minute".to_owned(),
        MINUTE..HOUR => count(seconds / MINUTE, "minute"),
        _ => {
            let minutes = seconds % HOUR / MINUTE;
            let hours = count(seconds / HOUR, "hour");
            if minutes == 0 {
                hours
            } else {
                format!("{hours} {}", count(minutes, "minute"))
            }
        }
    }
}

fn step(record: &Record) -> Option<Step> {
    let (text, is_running) = match &record.body {
        RecordBody::Tool(call) if call.name == TICKET_RECEIVED => return None,
        RecordBody::Tool(call) => {
            let tool = Tool::of_call(call);
            if is_noise(&tool, call.state) {
                return None;
            }
            (tool.sentence(), call.state == ToolState::Running)
        }
        RecordBody::Assistant { text } => (text.trim().lines().next()?.to_owned(), false),
        _ => return None,
    };
    Some(Step {
        at: record.at,
        text,
        is_running,
    })
}

impl Steps {
    /// Read the transcript again if it changed.
    fn update(&mut self, place: &Place, planning: Planning) {
        if self.planning != Some(planning) {
            *self = Self {
                planning: Some(planning),
                ..Self::default()
            };
        }
        let Some(transcript) = place.floor.transcript(planning.agent, self.revision) else {
            return;
        };
        self.revision = Some(transcript.revision);
        let records = &transcript.records;
        let is_early = |record: &Record| record.at.is_none_or(|at| at < planning.start);
        let is_late = |record: &Record| {
            let end = planning.end.unwrap_or(i64::MAX);
            record.at.is_some_and(|at| at > end)
        };
        let title = format!("#{}: ", planning.ticket);
        let is_received = |record: &Record| match &record.body {
            RecordBody::Tool(call) => {
                call.name == TICKET_RECEIVED && call.preview.starts_with(&title)
            }
            _ => false,
        };
        // The times are in seconds. The row of the ticket is exact.
        let received = records
            .iter()
            .rposition(|record| is_received(record) && !is_early(record) && !is_late(record));
        let first = received.unwrap_or_else(|| {
            let mut records = records.iter();
            records
                .position(|record| !is_early(record))
                .unwrap_or(transcript.records.len())
        });
        self.steps = records[first..]
            .iter()
            .take_while(|record| !is_late(record))
            .filter_map(|record| step(record))
            .collect();
    }
}

/// The linked to-dos and all to-dos below them, with their depth.
fn linked<'a>(tree: &'a TodoTree, roots: &[TodoId]) -> Vec<(&'a Todo, usize)> {
    let roots: BTreeSet<TodoId> = roots.iter().copied().collect();
    let mut base: Option<usize> = None;
    let mut found = Vec::new();
    for todo in tree.walk() {
        let depth = todo.depth as usize;
        base = base.filter(|base| depth > *base);
        if base.is_none() && roots.contains(&todo.id()) {
            base = Some(depth);
        }
        if let Some(base) = base {
            found.push((todo, depth - base));
        }
    }
    found
}

/// The ticket that a to-do belongs to.
pub fn ticket_of(tickets: &TicketsView, tree: &TodoTree, todo: &Todo) -> Option<TicketId> {
    let ids: Vec<TodoId> = std::iter::once(todo.id())
        .chain(tree.ancestors(todo).map(Todo::id))
        .collect();
    let mut tickets = tickets.tickets.iter().rev();
    let found = tickets.find(|view| view.ticket.todos().iter().any(|todo| ids.contains(todo)))?;
    Some(found.ticket.id)
}

/// A muted label, its value and a muted note.
pub type Fact<'a> = (&'a str, String, String);

/// Rows with a muted label. The values begin at the same column. A long label ends before the middle.
/// Returns the width of the labels.
pub fn draw_facts(ui: &mut Ui, space: &mut Rect, facts: &[Fact]) -> f32 {
    let widest = facts.iter().map(|(label, ..)| columns(label)).max();
    let most = space.width as i32 / ui.cell / 2;
    let indent = ((widest.unwrap_or(0) + 1).min(most) * ui.cell) as f32;
    let (text, muted, cell) = (ui.theme.text, ui.theme.muted, ui.cell as f32);
    for (label, value, note) in facts {
        let mut row = take_row(space, ui.line as f32, 0.0);
        let width = indent - cell;
        ui.label(label, Rect { width, ..row }, muted);
        row.x += indent;
        row.width -= indent;
        ui.label(value, row, text);
        let used = if value.is_empty() {
            0.0
        } else {
            (columns(value) + 1) as f32 * cell
        };
        row.x += used;
        row.width -= used;
        ui.label(note, row, muted);
    }
    space.y += GAP as f32;
    space.height -= GAP as f32;
    indent
}

fn by(place: &Place, agent: Option<AgentId>, time: &str) -> String {
    let name = agent.and_then(|agent| agent_name(place, agent));
    format!("by {}, {time}", name.unwrap_or(LEFT))
}

impl Tickets {
    /// The window opens. It shows the newest ticket, or the open draft.
    pub fn open(&mut self) {
        if !matches!(self.view.subject, Some(Subject::Draft(_))) {
            self.view.subject = None;
        }
    }

    pub fn show(&mut self, ticket: TicketId) {
        self.select(Subject::Ticket(ticket));
    }

    pub fn view(&self) -> &View {
        &self.view
    }

    /// Another window opens. An open question is then answered with no.
    pub fn leave(&mut self) -> View {
        self.confirms_delete = false;
        self.menu = None;
        let next = View {
            subject: self.view.subject,
            list: self.view.list,
            hides_done: self.view.hides_done,
            ..View::default()
        };
        std::mem::replace(&mut self.view, next)
    }

    /// The user goes back. A ticket that is gone is not an error here.
    pub fn restore(&mut self, view: View, tickets: &TicketsView) {
        self.view = view;
        let ticket = self.view.ticket();
        if ticket.is_some_and(|ticket| tickets.get(ticket).is_none()) {
            self.view.subject = None;
        }
    }

    fn select(&mut self, subject: Subject) {
        if self.view.subject != Some(subject) {
            self.view.subject = Some(subject);
            self.view.stage = None;
            self.view.chips = Chips::default();
            self.view.document = Document::default();
            self.view.todos_scroll = Scroll::default();
        }
        self.confirms_delete = false;
    }

    /// Escape answers an open question or closes a list first. Returns false if there is none.
    pub fn keep(&mut self) -> bool {
        let asked = std::mem::take(&mut self.confirms_delete);
        let opened = self.menu.take().is_some();
        let draft = match self.view.subject {
            Some(Subject::Draft(id)) => self.drafts.get_mut(&id),
            _ => None,
        };
        asked || opened || draft.is_some_and(|draft| draft.composer.escape())
    }

    /// Another thread still reads a file for the window.
    pub fn is_loading(&self) -> bool {
        let is_open = |id: &Option<TicketId>| self.view.subject == Some(Subject::Draft(*id));
        let mut drafts = self.drafts.iter();
        (self.shows_files && self.view.gallery.is_loading())
            || (self.shows_mail && self.view.chain.is_loading())
            || drafts.any(|(id, draft)| is_open(id) && draft.composer.is_loading())
    }

    pub fn update(&mut self, ui: &mut Ui, frame: Frame) {
        let Frame {
            place,
            header,
            body,
            message,
            go,
            ..
        } = frame;
        self.shows_files = false;
        self.shows_mail = false;
        self.finish_saves(message);
        // A save can be newer than the view of this frame.
        let floor = place.floor.view();
        let place = &Place {
            view: &floor,
            ..*place
        };
        let tickets = &floor.tickets;
        self.take_drop(ui, place, message);
        self.find_subject(tickets, message);

        let accept = ui.accept;
        let menu_was_open = self.menu.is_some();
        ui.accept &= !menu_was_open;
        let selector = self.draw_header(ui, place, header);
        let list = Rect {
            width: (body.width * LIST_PERCENT / 100.0).trunc(),
            ..body
        };
        let x = list.right() + 2.0 * GAP as f32;
        let pane = Rect::new(x, body.y, body.right() - x, body.height);
        self.draw_list(ui, tickets, list, message);
        match self.view.subject {
            Some(Subject::Ticket(id)) => {
                if let Some(view) = tickets.get(id) {
                    self.draw_ticket(ui, place, view, pane, &mut Effects { message, go });
                }
            }
            Some(Subject::Draft(id)) => self.draw_draft(ui, place, id, pane, message),
            None => {}
        }
        if menu_was_open {
            ui.accept = accept;
            let screen = Rect {
                y: header.y,
                height: body.bottom() - header.y,
                ..body
            };
            self.update_menu(ui, place, selector, screen, message);
        }
    }

    fn finish_saves(&mut self, message: &mut Message) {
        let mut saved = Vec::new();
        for (id, draft) in &mut self.drafts {
            let Some(saving) = &draft.saving else {
                continue;
            };
            match saving.try_recv() {
                Ok(Ok(ticket)) => saved.push((*id, ticket)),
                Ok(Err(error)) => {
                    draft.saving = None;
                    message.error(error);
                }
                Err(TryRecvError::Empty) => {}
                Err(TryRecvError::Disconnected) => {
                    draft.saving = None;
                    message.error(NOT_SAVED);
                }
            }
        }
        for (id, ticket) in saved {
            self.drafts.remove(&id);
            message.clear();
            if self.view.subject == Some(Subject::Draft(id)) {
                self.select(Subject::Ticket(ticket));
            }
        }
    }

    fn new_draft(&mut self, place: &Place) -> &mut Draft {
        self.select(Subject::Draft(None));
        self.drafts.entry(None).or_insert_with(|| Draft {
            composer: Composer::new(&place.view.path),
            saving: None,
        })
    }

    /// Files that the user drops go to the open editor, or to a new ticket.
    fn take_drop(&mut self, ui: &mut Ui, place: &Place, message: &mut Message) {
        if !ui.accept {
            return;
        }
        let files: Vec<PathBuf> = ui.input.take_files();
        if files.is_empty() {
            return;
        }
        let draft = match self.view.subject {
            Some(Subject::Draft(id)) if self.drafts.contains_key(&id) => {
                self.drafts.entry(id).or_default()
            }
            _ => self.new_draft(place),
        };
        if draft.saving.is_some() {
            message.error(STILL_SAVING);
        } else {
            draft.composer.drop_files(files, ui.clock.elapsed);
        }
    }

    fn is_listed(&self, view: &TicketView) -> bool {
        !self.view.hides_done || !is_ended(view.status)
    }

    fn find_subject(&mut self, tickets: &TicketsView, message: &mut Message) {
        let is_there = match self.view.subject {
            None => false,
            Some(Subject::Draft(id)) => self.drafts.contains_key(&id),
            Some(Subject::Ticket(id)) => {
                let found = tickets.get(id).is_some();
                if !found {
                    message.error(DELETED);
                }
                found
            }
        };
        if !is_there {
            let mut newest = tickets.tickets.iter().rev();
            let newest = newest.find(|view| self.is_listed(view));
            self.view.subject = None;
            if let Some(newest) = newest {
                self.select(Subject::Ticket(newest.ticket.id));
            }
        }
    }

    /// Returns the place of the selector.
    fn draw_header(&mut self, ui: &mut Ui, place: &Place, header: Rect) -> Rect {
        let gap = GAP as f32;
        let add = Rect {
            width: ui.button_width(NEW) as f32,
            ..header
        };
        if ui.button(NEW, "", add, true, ButtonKind::Primary) {
            self.new_draft(place);
        }
        let filter = if self.view.hides_done {
            SHOW_DONE
        } else {
            HIDE_DONE
        };
        let toggle = Rect {
            x: add.right() + gap,
            width: ui.button_width(filter) as f32,
            ..header
        };
        if ui.button(filter, "", toggle, true, ButtonKind::Plain) {
            self.view.hides_done = !self.view.hides_done;
            self.view.list.scroll = 0;
            let tickets = &place.view.tickets;
            if let Some(Subject::Ticket(id)) = self.view.subject
                && tickets.get(id).is_some_and(|view| !self.is_listed(view))
            {
                self.view.subject = None;
            }
        }
        // The selector gets narrow before the label goes away.
        let label = (columns(GOES_TO) * ui.cell) as f32;
        let left = toggle.right() + 2.0 * gap + label + gap;
        let columns: String = " ".repeat(HANDLER_COLUMNS as usize);
        let width = (ui.select_width(&columns) as f32).min(header.right() - gap - left);
        let selector = Rect {
            x: header.right() - gap - width,
            width,
            ..header
        };
        let text = Rect {
            x: selector.x - gap - label,
            width: label,
            ..header
        };
        let muted = ui.theme.muted;
        ui.label(GOES_TO, text, muted);
        let handler = place.view.tickets.handler;
        let handlers = handlers(place);
        // The tickets of an agent that left go to the team lead.
        let chosen = handlers.iter().find(|(known, _)| *known == handler);
        let value = chosen.or(handlers.first()).map_or("", |(_, name)| name);
        let is_open = self.menu.is_some();
        if ui.select_box(GOES_TO, value, selector, is_open, true) {
            self.menu = Some(Menu::default());
        }
        selector
    }

    fn update_menu(
        &mut self,
        ui: &mut Ui,
        place: &Place,
        selector: Rect,
        screen: Rect,
        message: &mut Message,
    ) {
        let Some(menu) = &mut self.menu else { return };
        let handlers = handlers(place);
        let names: Vec<&str> = handlers.iter().map(|(_, name)| name.as_str()).collect();
        let answer = menu.update(ui, &names, selector, screen);
        if let Some(picked) = answer.picked {
            let change = TicketChange::SetHandler(handlers[picked].0);
            message.execute(place, Command::Ticket(change));
        }
        if answer.closes {
            self.menu = None;
        }
    }

    fn draw_list(&mut self, ui: &mut Ui, tickets: &TicketsView, area: Rect, message: &mut Message) {
        let all = tickets.tickets.iter().rev();
        let shown: Vec<&TicketView> = all.filter(|view| self.is_listed(view)).collect();
        let selected = match self.view.subject {
            Some(Subject::Ticket(id)) => shown.iter().position(|view| view.ticket.id == id),
            _ => None,
        };
        self.view.list.selected = selected;
        let keys = !matches!(self.view.subject, Some(Subject::Draft(_)));
        let height = ui.line + LIST_LEADING;
        let list = ui.high_list(area, shown.len(), height, keys, &mut self.view.list);
        if shown.is_empty() {
            let is_empty = tickets.tickets.is_empty();
            let mut row = list.row(0);
            row.x += ui.cell as f32;
            row.width -= ui.cell as f32;
            let color = ui.theme.muted;
            ui.label(if is_empty { EMPTY } else { ALL_HIDDEN }, row, color);
        }
        let names = shown.iter().map(|view| view.ticket.source.label());
        let source = name_columns(ui, area, names, SOURCE_COLUMNS);
        let mut next = self.view.list.selected;
        for (i, view) in shown.iter().enumerate().take(list.end).skip(list.first) {
            let row = list.row(i);
            draw_ticket_row(ui, view, row, source, Some(i) == selected);
            if ui.is_clicked(ROW, &view.ticket.title, row) {
                next = Some(i);
            }
        }
        if let Some(next) = next.filter(|_| next != selected) {
            self.select(Subject::Ticket(shown[next].ticket.id));
            message.clear();
        }
    }

    fn draw_draft(
        &mut self,
        ui: &mut Ui,
        place: &Place,
        id: Option<TicketId>,
        area: Rect,
        message: &mut Message,
    ) {
        let Some(draft) = self.drafts.get_mut(&id) else {
            return;
        };
        let task = Task {
            labels: &Labels::TICKET,
            submit: if id.is_none() { CREATE } else { SAVE },
            can_submit: true,
            is_busy: draft.saving.is_some(),
            printer: &place.view.printer,
            voice: Voice::new(place.settings, Field::Ticket(id)),
        };
        let answer = draft
            .composer
            .update(ui, area, task, |problem| message.error(problem));
        match answer {
            None => {}
            Some(Answer::Submit) => {
                message.clear();
                draft.saving = Some(place.floor.save_ticket(id, draft.composer.form()));
            }
            Some(Answer::Cancel) => {
                message.clear();
                self.drafts.remove(&id);
                match id {
                    Some(id) => self.select(Subject::Ticket(id)),
                    None => self.view.subject = None,
                }
            }
        }
    }

    fn draw_ticket(
        &mut self,
        ui: &mut Ui,
        place: &Place,
        view: &TicketView,
        area: Rect,
        effects: &mut Effects,
    ) {
        let gap = GAP as f32;
        let mut space = area;
        draw_title(ui, &view.ticket, &mut space);
        let row = take_row(&mut space, ui.button_height() as f32, gap);
        let stage = self.draw_stages(ui, view, row);
        let button = ui.button_height() as f32;
        let buttons = Rect {
            y: area.bottom() - button,
            height: button,
            ..area
        };
        space.height -= button + gap;
        // It belongs to the current status.
        let mail = view.mail.filter(|_| stage == view.status);
        let mail = mail.and_then(|mail| place.view.mails.get(mail));
        match stage {
            _ if let Some(mail) = mail => self.draw_mail(ui, place, mail, space, effects),
            TicketStatus::New => self.draw_new(ui, place.view, view, space, effects.go),
            TicketStatus::Planning => self.draw_planning(ui, place, view, space),
            TicketStatus::Planned | TicketStatus::Done => {
                self.draw_todos(ui, place, view, stage, space);
            }
            TicketStatus::Declined | TicketStatus::NeedsYou => {
                self.draw_reason(ui, place, view, space);
            }
        }
        if self.confirms_delete {
            self.ask_delete(ui, place, view, buttons, effects.message);
            return;
        }
        let place_of = Rect {
            width: ui.button_width(todos::DELETE) as f32,
            ..buttons
        };
        if ui.button(todos::DELETE, "", place_of, true, ButtonKind::Danger) {
            self.confirms_delete = true;
        }
        self.draw_actions(ui, place, view, (stage, mail), buttons, effects);
    }

    /// The user can answer a mail only in its own window.
    fn draw_mail(
        &mut self,
        ui: &mut Ui,
        place: &Place,
        mail: &MailView,
        space: Rect,
        effects: &mut Effects,
    ) {
        if ui.accept {
            mails::mark_read(place, mail, effects.message);
        }
        self.shows_mail = true;
        if let Some(file) = self.view.chain.draw(ui, place.view, mail, space, None) {
            *effects.go = Some(Go::File(file));
        }
    }

    /// The buttons at the right end.
    fn draw_actions(
        &mut self,
        ui: &mut Ui,
        place: &Place,
        view: &TicketView,
        (stage, mail): (TicketStatus, Option<&MailView>),
        row: Rect,
        effects: &mut Effects,
    ) {
        let ticket = &view.ticket;
        let mut right = row.right();
        let mut button = |label: &str, kind| {
            let area = ui.from_right(&mut right, row.y, label);
            ui.button(label, "", area, true, kind)
        };
        // The next button is less important than the reply.
        let kind = if mail.is_some() {
            ButtonKind::Plain
        } else {
            ButtonKind::Primary
        };
        if let Some(mail) = mail
            && button(REPLY, ButtonKind::Primary)
        {
            *effects.go = Some(Go::Reply(mail.mail.id));
        }
        match stage {
            TicketStatus::New => {
                if view.status == TicketStatus::New && button(EDIT, ButtonKind::Plain) {
                    let id = Some(ticket.id);
                    self.drafts.entry(id).or_insert_with(|| Draft {
                        composer: Composer::edit(
                            &place.view.path,
                            &ticket.title,
                            &ticket.body,
                            &view.attachments,
                        ),
                        saving: None,
                    });
                    self.select(Subject::Draft(id));
                    effects.message.clear();
                }
            }
            TicketStatus::Planning => {
                let agent = planning(ticket).map(|planning| planning.agent);
                if let Some(agent) = agent
                    && let Some(name) = agent_name(place, agent)
                    && button(&format!("Open chat with {name}"), ButtonKind::Primary)
                {
                    *effects.go = Some(Go::Chat(agent));
                }
            }
            TicketStatus::Planned | TicketStatus::Done => {
                let mut todos = ticket.todos().iter().copied();
                if let Some(todo) = todos.find(|todo| place.view.todos.get(*todo).is_some())
                    && button(SHOW_ON_WHITEBOARD, kind)
                {
                    *effects.go = Some(Go::Whiteboard(todo));
                }
            }
            // The answer to the question starts the work again.
            TicketStatus::NeedsYou if mail.is_some() => {}
            TicketStatus::Declined | TicketStatus::NeedsYou => {
                if button(TRY_AGAIN, kind) {
                    let change = TicketChange::Retry { ticket: ticket.id };
                    effects.message.execute(place, Command::Ticket(change));
                    self.view.stage = None;
                }
            }
        }
    }

    fn ask_delete(
        &mut self,
        ui: &mut Ui,
        place: &Place,
        view: &TicketView,
        row: Rect,
        message: &mut Message,
    ) {
        let id = view.ticket.id;
        let answer = todos::ask_delete(ui, row, &format!("Delete #{id}?"), todos::KEEP);
        if answer == Some(false) {
            self.confirms_delete = false;
        }
        let confirmed = answer == Some(true);

        let change = TicketChange::Delete { ticket: id };
        if confirmed && message.execute(place, Command::Ticket(change)).is_some() {
            self.drafts.remove(&Some(id));
            self.view.subject = None;
            self.confirms_delete = false;
        }
    }

    /// Returns the open tab.
    fn draw_stages(&mut self, ui: &mut Ui, view: &TicketView, row: Rect) -> TicketStatus {
        let (stages, reached) = stages(view);
        let is_reached = |stage: &TicketStatus| stages[..reached].contains(stage);
        self.view.stage = self.view.stage.filter(is_reached);
        let open = self.view.stage.unwrap_or(view.status);
        // The current stage has no mark, but the last one can be finished too.
        let is_finished = |stage: TicketStatus| {
            is_reached(&stage) && (stage != view.status || stage == TicketStatus::Done)
        };
        let label = |stage: TicketStatus, marks: bool| {
            let mark = if marks && is_finished(stage) && stage != open {
                REACHED_MARK
            } else {
                ""
            };
            format!("{mark}{}", stage.label())
        };
        let spaces = stages.len() as i32 - 1;
        let width = |marks: bool, space: i32| {
            let tabs = stages.iter();
            tabs.map(|stage| ui.button_width(&label(*stage, marks)))
                .sum::<i32>()
                + spaces * space * ui.cell
        };
        let looks = [(true, 3), (true, 1), (false, 1)];
        let fits = |(marks, space): &(bool, i32)| width(*marks, *space) <= row.width as i32;
        let (marks, space) = looks.into_iter().find(fits).unwrap_or((false, 1));
        let mut x = row.x;
        let height = (ui.line + 2 * GAP) as f32;
        for (i, stage) in stages.iter().enumerate() {
            let label = label(*stage, marks);
            let area = Rect {
                x,
                width: ui.button_width(&label) as f32,
                y: row.y + ((row.height - height) / 2.0).max(0.0).trunc(),
                height: height.min(row.height),
            };
            let kind = if *stage == open {
                ButtonKind::Primary
            } else {
                ButtonKind::Plain
            };
            if ui.button(&label, "", area, is_reached(stage), kind) {
                self.view.stage = (*stage != view.status).then_some(*stage);
                self.confirms_delete = false;
            }
            if label.starts_with(REACHED_MARK) {
                let mark = Rect {
                    x: area.x + ((area.width as i32 - columns(&label) * ui.cell) / 2) as f32,
                    width: ui.cell as f32,
                    ..area
                };
                let color = ui.theme.heading;
                ui.label(REACHED_MARK.trim_end(), mark, color);
            }
            x = area.right();
            if i < spaces as usize {
                let sign = Rect {
                    x: x + ((space / 2) * ui.cell) as f32,
                    width: ui.cell as f32,
                    ..row
                };
                let color = ui.theme.muted;
                ui.label(">", sign, color);
                x += (space * ui.cell) as f32;
            }
        }
        open
    }

    fn draw_new(
        &mut self,
        ui: &mut Ui,
        floor: &FloorView,
        view: &TicketView,
        mut space: Rect,
        go: &mut Option<Go>,
    ) {
        let ticket = &view.ticket;
        let source = &ticket.source;
        let time = ui.clock.text(ticket.created_at, TimeFormat::Message);
        let from = format!("{}, {time}", source.label());
        let mut facts = vec![(FROM, from, String::new())];
        let mut fields = source.fields.as_slice();
        if let Some(url) = &source.url {
            // The title of a page and its address share a row.
            facts.push(match fields {
                [(name, title), rest @ ..] if source.source == BROWSER_SOURCE && name == PAGE => {
                    fields = rest;
                    (PAGE, title.clone(), url.clone())
                }
                _ => (URL, url.clone(), String::new()),
            });
        }
        for (name, value) in fields {
            facts.push((name, value.clone(), String::new()));
        }
        // Many facts scroll with the text, so the text keeps its place.
        let rows = LOW_ROWS.max(2 * facts.len() as i32);
        let is_low = space.height < (rows * ui.line) as f32;
        if !is_low {
            draw_facts(ui, &mut space, &facts);
        }
        let paths = view.attachments.iter().map(|file| file.path.as_path());
        self.view.gallery.show(paths, ui.clock.elapsed);
        self.shows_files = true;
        let files: Vec<File> = view
            .attachments
            .iter()
            .map(|file| File {
                name: &file.name,
                path: Some(&file.path),
                preview: self.view.gallery.get(&file.path),
            })
            .collect();
        let chip = match self
            .view
            .chips
            .update(ui, &mut space, &files, ChipChange::Nothing)
        {
            Some(ChipAction::Select(index)) => Some(index),
            Some(ChipAction::Remove(_) | ChipAction::Attach) | None => None,
        };
        let mut document = Paper {
            name: BODY,
            id: TextId::Ticket(ticket.id),
            text: &ticket.body,
            files: &files,
            head: None,
            library: Some(Library { floor, agent: None }),
        };
        let mut head = |ui: &mut Ui, mut space: Rect| {
            draw_facts(ui, &mut space, &facts);
        };
        if is_low {
            document.head = Some((facts.len() as i32 * ui.line + GAP, &mut head));
        }
        let clicked = self.view.document.draw(ui, space, document);
        if let Some(index) = chip.or(clicked) {
            *go = Some(Go::File(view.attachments[index].file));
        }
    }

    fn draw_planning(&mut self, ui: &mut Ui, place: &Place, view: &TicketView, mut space: Rect) {
        let Some(planning) = planning(&view.ticket) else {
            return;
        };
        let time = ui.clock.text(planning.start, TimeFormat::Message);
        let end = planning.end.unwrap_or(ui.clock.now);
        let working = if planning.end.is_none() {
            WORKING
        } else {
            WORKED
        };
        let duration = format!("for {}", duration_text(end - planning.start));
        draw_facts(
            ui,
            &mut space,
            &[
                (TAKEN, by(place, Some(planning.agent), &time), String::new()),
                (working, duration, String::new()),
            ],
        );
        self.view.steps.update(place, planning);
        let steps = &self.view.steps.steps;
        let agent = place.view.agent(planning.agent);
        // Between two tools, the agent has only a status.
        let status = agent
            .filter(|_| planning.end.is_none() && !steps.iter().any(|step| step.is_running))
            .map(|agent| agent.summary.status.as_str())
            .filter(|status| !status.is_empty());
        let note = (steps.is_empty() && planning.end.is_some()).then_some(NO_STEPS);
        let step_height = ui.line + ROW_LEADING;
        let rows = steps.len() + usize::from(status.or(note).is_some());
        let content = rows as i32 * step_height;
        let scroll = &mut self.view.steps.scroll;
        let area = ui.scroll_area(STEPS, space, content, true, scroll);
        let mut row = Rect {
            y: area.y - scroll.offset as f32,
            height: step_height as f32,
            ..area
        };
        let (text, muted, heading) = (ui.theme.text, ui.theme.muted, ui.theme.heading);
        // A time of another day is longer.
        let times: Vec<String> = steps
            .iter()
            .map(|step| match step.at {
                _ if step.is_running && planning.end.is_none() => NOW.to_owned(),
                Some(at) => ui.clock.text(at, TimeFormat::Short),
                None => String::new(),
            })
            .collect();
        let widest = times.iter().map(|time| columns(time)).max();
        let indent = ((widest.unwrap_or(0).max(TIME_COLUMNS) + 1) * ui.cell) as f32;
        let mut line = |time: &str, what: &str, colors: (Color, Color)| {
            if row.bottom() > area.y && row.y < area.bottom() {
                ui.label(time, row, colors.0);
                let place = Rect {
                    x: row.x + indent,
                    width: row.width - indent,
                    ..row
                };
                ui.label(what, place, colors.1);
            }
            row.y += row.height;
        };
        for (step, time) in steps.iter().zip(&times) {
            let colors = if time == NOW {
                (heading, heading)
            } else {
                (muted, text)
            };
            line(time, &step.text, colors);
        }
        if let Some(status) = status {
            line(NOW, status, (heading, heading));
        }
        if let Some(note) = note {
            let color = ui.theme.muted;
            ui.label(note, row, color);
        }
        ui.end_scroll();
    }

    fn draw_todos(
        &mut self,
        ui: &mut Ui,
        place: &Place,
        view: &TicketView,
        stage: TicketStatus,
        mut space: Rect,
    ) {
        let change = change_to(&view.ticket, stage);
        let time = change.map(|change| ui.clock.text(change.at, TimeFormat::Message));
        let time = time.unwrap_or_default();
        let fact = if stage == TicketStatus::Done {
            time
        } else {
            by(place, change.and_then(|change| change.agent), &time)
        };
        draw_facts(ui, &mut space, &[(stage.label(), fact, String::new())]);
        let todos = linked(&place.view.todos, view.ticket.todos());
        let ended = |todo: &&Todo| todos::is_finished(todo.record.status);
        let leaves = todos.iter().map(|(todo, _)| *todo);
        let leaves: Vec<&Todo> = leaves.filter(|todo| !todo.has_children()).collect();
        let part = leaves.iter().copied().filter(ended).count() as f32 / leaves.len().max(1) as f32;
        let b = ui.border as f32;
        let height = (BAR_HEIGHT * ui.scale).trunc() + 2.0 * b;
        let bar = take_row(&mut space, height, GAP as f32);
        let (border, fill, led) = (ui.theme.border, ui.theme.input, ui.theme.led);
        ui.bordered(bar, border, fill);
        let done = bar.shrink(b);
        let width = (done.width * part).trunc();
        ui.fill(Rect { width, ..done }, led);

        let row_height = ui.line + ROW_LEADING;
        let content = todos.len() as i32 * row_height;
        let area = ui.scroll_area(TODOS, space, content, false, &mut self.view.todos_scroll);
        let mut row = Rect {
            y: area.y - self.view.todos_scroll.offset as f32,
            height: row_height as f32,
            ..area
        };
        for (todo, depth) in todos {
            if row.bottom() > area.y && row.y < area.bottom() {
                draw_todo(ui, place, todo, depth, row);
            }
            row.y += row.height;
        }
        ui.end_scroll();
    }

    fn draw_reason(&mut self, ui: &mut Ui, place: &Place, view: &TicketView, mut space: Rect) {
        let change = change_to(&view.ticket, view.status);
        let time = change.map(|change| ui.clock.text(change.at, TimeFormat::Message));
        let time = time.unwrap_or_default();
        let (label, fact) = if view.status == TicketStatus::Declined {
            let agent = view.ticket.handler();
            (view.status.label(), by(place, agent, &time))
        } else {
            (view.status.label(), time)
        };
        draw_facts(ui, &mut space, &[(label, fact, String::new())]);
        let reason = view.reason.as_deref().unwrap_or_default();
        let mut paper = Paper::new(REASON, TextId::Reason(view.ticket.id), reason, &[]);
        paper.library = Some(Library {
            floor: place.view,
            agent: view.ticket.handler(),
        });
        self.view.document.draw(ui, space, paper);
    }
}

fn handlers(place: &Place) -> Vec<(TicketHandler, String)> {
    let lead = place.view.tickets.team_lead;
    let lead = lead.and_then(|lead| agent_name(place, lead));
    let lead = lead.map_or_else(
        || TEAM_LEAD.to_owned(),
        |name| format!("{TEAM_LEAD} ({name})"),
    );
    let agents = agents_by_desk(place);
    let agents = agents
        .iter()
        .map(|agent| (TicketHandler::Agent(agent.id), agent.name.clone()));
    std::iter::once((TicketHandler::TeamLead, lead))
        .chain(agents)
        .chain([(TicketHandler::Nobody, NOBODY.to_owned())])
        .collect()
}

fn draw_ticket_row(
    ui: &mut Ui,
    view: &TicketView,
    row: Rect,
    source_columns: i32,
    is_selected: bool,
) {
    let cell = ui.cell as f32;
    let ticket = &view.ticket;
    ui.list_row(row, is_selected);
    let theme = &ui.theme;
    let muted = if is_selected {
        theme.accent_text
    } else {
        theme.muted
    };
    let color = if is_selected {
        theme.accent_text
    } else if is_ended(view.status) {
        theme.muted
    } else {
        theme.text
    };
    let mark_color = if view.status == TicketStatus::NeedsYou {
        theme.memo_in_border
    } else {
        theme.heading
    };
    let mut rest = Rect {
        x: row.x + cell,
        width: row.width - 2.0 * cell,
        ..row
    };
    let mut cut = |columns: i32| {
        let width = columns as f32 * cell;
        rest.width -= width + cell;
        Rect {
            x: rest.right() + cell,
            width,
            ..rest
        }
    };
    let time = ui.clock.text(ticket.created_at, TimeFormat::Short);
    let mut time_area = cut(TIME_COLUMNS);
    let source_area = cut(source_columns);
    let shift = (TIME_COLUMNS - columns(&time)).max(0) as f32 * cell;
    time_area.x += shift;
    time_area.width -= shift;
    ui.label(mark(view.status), rest, mark_color);
    let title = Rect {
        x: rest.x + MARK_COLUMNS as f32 * cell,
        width: rest.width - MARK_COLUMNS as f32 * cell,
        ..rest
    };
    ui.label(&format!("#{} {}", ticket.id, ticket.title), title, color);
    ui.label(ticket.source.label(), source_area, muted);
    ui.label(&time, time_area, muted);
}

fn draw_title(ui: &mut Ui, ticket: &Ticket, space: &mut Rect) {
    let number = format!("#{} ", ticket.id);
    let indent = columns(&number) * ui.cell;
    let width = space.width as i32 - indent;
    let height = ui.text_height(&ticket.title, width, Some(TITLE_ROWS));
    let row = take_row(space, height as f32, GAP as f32);
    let (muted, heading) = (ui.theme.muted, ui.theme.heading);
    let line = Rect {
        height: ui.line as f32,
        ..row
    };
    ui.label(&number, line, muted);
    let at = (row.x as i32 + indent, row.y as i32);
    ui.paragraph(&ticket.title, at, width, Some(TITLE_ROWS), heading);
}

fn draw_todo(ui: &mut Ui, place: &Place, todo: &Todo, depth: usize, row: Rect) {
    let cell = ui.cell as f32;
    let record = &todo.record;
    let status = record.status;
    let indent = (INDENT_COLUMNS * depth as i32) as f32 * cell;
    let mut rest = Rect {
        x: row.x + indent,
        width: row.width - indent,
        ..row
    };
    let agent = record
        .assigned_to
        .and_then(|agent| agent_name(place, agent));
    if let Some(name) = agent {
        let width = (columns(name) as f32 * cell).min(rest.width / 3.0);
        let area = Rect {
            x: rest.right() - width,
            width,
            ..rest
        };
        rest.width -= width + cell;
        let muted = ui.theme.muted;
        ui.label(name, area, muted);
    }
    let color = todos::status_color(ui, status);
    ui.label(todos::mark(status), rest, color);
    let title = Rect {
        x: rest.x + MARK_COLUMNS as f32 * cell,
        width: rest.width - MARK_COLUMNS as f32 * cell,
        ..rest
    };
    let color = if todos::is_finished(status) {
        ui.theme.muted
    } else {
        ui.theme.text
    };
    ui.label(&format!("#{} {}", todo.id(), record.title), title, color);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_duration_is_short() {
        let texts = [0, 59, 60, 185, 3600, 7260].map(duration_text);
        let expected = [
            "less than a minute",
            "less than a minute",
            "1 minute",
            "3 minutes",
            "1 hour",
            "2 hours 1 minute",
        ];
        assert_eq!(texts, expected);
    }
}
