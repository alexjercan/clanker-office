//! The windows of the furniture and of the machines. They have the same case, header and message line.
use office_core::agent::AgentSummary;
use office_core::api::{Command, FloorView, Outcome};
use office_core::ids::{AgentId, FileId, MailId, TicketId, TodoId};
use office_sim::sim::Sim;

use super::canvas::Rect;
use super::computer::Place;
use super::controls::ButtonKind;
use super::files::{self, Files};
use super::inspector::Inspector;
use super::jobs::Jobs;
use super::lounge::Lounge;
use super::mails::{self, Mails};
use super::tickets::{self, Tickets};
use super::todos::{Board, UNSAVED};
use super::{GAP, Ui};
use crate::input::Key;

/// The largest size in text cells.
const SCREEN_COLUMNS: i32 = 116;
const SCREEN_ROWS: i32 = 27;
const CLOSE: &str = "X";
const WHITEBOARD: &str = "WHITEBOARD";
const PRINTER: &str = "PRINTER";
const SERVER_RACK: &str = "SERVER RACK";
const LOUNGE: &str = "OFFICE LOUNGE TERMINAL";
const MACHINE: &str = "MACHINE";
const TICKETS: &str = "TICKETS";
const MAIL: &str = "MAIL";
/// The names of the windows on the button that goes back.
const BACK_SIGN: &str = "<";
const TO_WHITEBOARD: &str = "Whiteboard";
const TO_PRINTER: &str = "Printer";
const TO_TICKETS: &str = "Tickets";
const TO_MAIL: &str = "Mail";

/// The line at the bottom of a window.
#[derive(Clone, Debug, Default)]
pub struct Message {
    text: String,
    good: bool,
}

impl Message {
    pub fn clear(&mut self) {
        self.text.clear();
    }

    pub fn error(&mut self, text: impl Into<String>) {
        self.text = text.into();
        self.good = false;
    }

    pub fn done(&mut self, text: impl Into<String>) {
        self.text = text.into();
        self.good = true;
    }

    pub fn text(&self) -> &str {
        &self.text
    }

    pub fn problem(&self) -> &str {
        if self.good { "" } else { &self.text }
    }

    /// Send a command, and show its error. An accepted command clears the line.
    pub fn execute(&mut self, place: &Place, command: Command) -> Option<Outcome> {
        match place.floor.execute(command) {
            Ok(outcome) => {
                self.clear();
                Some(outcome)
            }
            Err(error) => {
                self.error(error);
                None
            }
        }
    }

    /// Give the sound of an error, and draw the line.
    pub fn draw(&self, ui: &mut Ui, area: Rect) {
        ui.cues.error(self.problem());
        let color = ui.theme.heading;
        ui.label(&self.text, area, color);
    }
}

/// The agents of a floor, by desk.
pub fn agents_by_desk<'a>(place: &Place<'a>) -> Vec<&'a AgentSummary> {
    let mut agents: Vec<_> = place
        .view
        .agents
        .iter()
        .map(|agent| &agent.summary)
        .collect();
    agents.sort_by_key(|agent| agent.desk);
    agents
}

pub fn agent_name<'a>(place: &Place<'a>, id: AgentId) -> Option<&'a str> {
    let agent = place.view.agent(id)?;
    Some(&agent.summary.name)
}

/// What a floor keeps when these windows close.
#[derive(Debug, Default)]
pub struct Memory {
    pub board: Board,
    pub lounge: Lounge,
    pub tickets: Tickets,
    pub mails: Mails,
    pub printer: Files,
}

#[derive(Debug)]
pub enum Page {
    Whiteboard,
    Printer,
    ServerRack(Jobs),
    CoffeeTable,
    Tickets,
    Mail,
    Machine(Box<Inspector>),
}

impl Page {
    const fn label(&self) -> &'static str {
        match self {
            Self::Whiteboard => WHITEBOARD,
            Self::Printer => PRINTER,
            Self::ServerRack(_) => SERVER_RACK,
            Self::CoffeeTable => LOUNGE,
            Self::Tickets => TICKETS,
            Self::Mail => MAIL,
            Self::Machine(_) => MACHINE,
        }
    }
}

/// Another window that a page opens in its place.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Go {
    Chat(AgentId),
    Whiteboard(TodoId),
    Ticket(TicketId),
    Mail(MailId),
    /// The mail with the editor for a reply.
    Reply(MailId),
    File(FileId),
    /// The window before.
    Back,
}

/// A window before the open one, as the user left it. The machines, the server rack and the coffee table have
/// no links to another window.
#[derive(Debug)]
enum Stop {
    Whiteboard(Box<Board>),
    Printer(Box<files::View>),
    Tickets(Box<tickets::View>),
    Mail(Box<mails::View>),
}

/// The name of the tickets window for the user.
fn ticket_name(tickets: &tickets::View, view: &FloorView) -> String {
    let ticket = tickets.ticket();
    let ticket = ticket.filter(|ticket| view.tickets.get(*ticket).is_some());
    ticket.map_or_else(
        || TO_TICKETS.to_owned(),
        |ticket| format!("Ticket #{ticket}"),
    )
}

impl Stop {
    fn leave(page: &Page, memory: &mut Memory) -> Option<Self> {
        Some(match page {
            Page::Whiteboard => Self::Whiteboard(Box::new(memory.board.leave())),
            Page::Printer => Self::Printer(Box::new(memory.printer.leave())),
            Page::Tickets => Self::Tickets(Box::new(memory.tickets.leave())),
            Page::Mail => Self::Mail(Box::new(memory.mails.leave())),
            Page::ServerRack(_) | Page::CoffeeTable | Page::Machine(_) => return None,
        })
    }

    /// The link goes to this place. A reply ends by itself, so it is always a new place.
    fn is_at(&self, go: Go) -> bool {
        match (self, go) {
            (Self::Whiteboard(board), Go::Whiteboard(todo)) => board.todo() == Some(todo),
            (Self::Printer(files), Go::File(file)) => files.file() == Some(file),
            (Self::Tickets(tickets), Go::Ticket(ticket)) => tickets.ticket() == Some(ticket),
            (Self::Mail(mails), Go::Mail(mail)) => mails.mail() == Some(mail),
            _ => false,
        }
    }

    fn name(&self, view: &FloorView) -> String {
        match self {
            Self::Whiteboard(_) => TO_WHITEBOARD.to_owned(),
            Self::Printer(_) => TO_PRINTER.to_owned(),
            Self::Tickets(tickets) => ticket_name(tickets, view),
            Self::Mail(_) => TO_MAIL.to_owned(),
        }
    }
}

/// The button to the window before, at the left end of a row. The back button of the mouse does the same.
/// Returns true for a click, and takes the space of the button from the row.
pub fn draw_back(ui: &mut Ui, name: &str, row: &mut Rect) -> bool {
    let label = format!("{BACK_SIGN} {name}");
    let area = Rect {
        width: ui.button_width(&label) as f32,
        ..*row
    };
    let used = area.width + GAP as f32;
    row.x += used;
    row.width -= used;
    ui.button(&label, "", area, true, ButtonKind::Plain) || ui.accept && ui.input.back()
}

/// What happens after a frame of a window.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Next {
    Stay,
    Close,
    /// Open the computer of the agent in front of it.
    Chat(AgentId),
}

/// The parts of a window for its page.
pub struct Frame<'a, 'b> {
    pub place: &'a Place<'b>,
    pub sim: &'a Sim,
    pub header: Rect,
    pub body: Rect,
    pub message: &'a mut Message,
    /// The page writes the next window here.
    pub go: &'a mut Option<Go>,
}

/// An open window.
#[derive(Debug)]
pub struct Prop {
    page: Page,
    message: Message,
    /// The click that opened the window must not use its controls.
    opening: bool,
    /// The windows before this one. The last one is the next for the way back.
    trail: Vec<Stop>,
}

impl Prop {
    pub fn open(page: Page) -> Self {
        Self {
            page,
            message: Message::default(),
            opening: true,
            trail: Vec::new(),
        }
    }

    /// The name of the open place for a window in front of it.
    pub fn name(&self, memory: &Memory, view: &FloorView) -> String {
        match self.page {
            Page::Tickets => ticket_name(memory.tickets.view(), view),
            Page::Whiteboard => TO_WHITEBOARD.to_owned(),
            Page::Printer => TO_PRINTER.to_owned(),
            Page::Mail => TO_MAIL.to_owned(),
            Page::ServerRack(_) | Page::CoffeeTable | Page::Machine(_) => {
                self.page.label().to_owned()
            }
        }
    }

    pub fn page(&self) -> &Page {
        &self.page
    }

    pub fn message(&self) -> &str {
        self.message.text()
    }

    /// Another thread still reads a file for the window.
    pub fn is_loading(&self, memory: &Memory) -> bool {
        match &self.page {
            Page::Printer => memory.printer.is_loading(),
            Page::Tickets => memory.tickets.is_loading(),
            Page::Mail => memory.mails.is_loading(),
            _ => false,
        }
    }

    /// Call it when the window goes away.
    pub fn close(&self, place: &Place, memory: &mut Memory) {
        if matches!(self.page, Page::CoffeeTable) {
            memory.lounge.close(place.settings);
        }
    }

    /// Draw the window.
    pub fn update(&mut self, ui: &mut Ui, place: &Place, sim: &Sim, memory: &mut Memory) -> Next {
        let accept = ui.accept && !self.opening;
        self.opening = false;
        ui.accept = accept;
        let gap = GAP as f32;
        let mut goes_back = accept && ui.input.pressed(Key::KEY_ESCAPE);
        if goes_back {
            // Escape answers an open question first.
            goes_back = match self.page {
                Page::Whiteboard => !memory.board.keep(),
                Page::Tickets => !memory.tickets.keep(),
                Page::Mail => !memory.mails.keep(),
                Page::Printer => !memory.printer.keep(),
                _ => true,
            };
        }
        let label = self.page.label();
        let case = ui.case(label, SCREEN_COLUMNS * ui.cell, SCREEN_ROWS * ui.line);
        let content = case.screen.shrink(gap);
        let mut right = content.right();
        let close = ui.from_right(&mut right, content.y, CLOSE);
        let mut closes = ui.button(CLOSE, "", close, true, ButtonKind::Plain);
        let height = ui.button_height() as f32;
        let mut header = Rect::new(content.x, content.y, right - content.x, height);
        if let Some(stop) = self.trail.last() {
            goes_back |= draw_back(ui, &stop.name(place.view), &mut header);
        }
        // The printer has no other buttons above its page.
        let top = match self.page {
            Page::Printer if self.trail.is_empty() => content.y,
            _ => header.bottom() + gap,
        };

        let line = Rect {
            y: content.bottom() - ui.line as f32,
            height: ui.line as f32,
            ..content
        };
        let mut go = None;
        let frame = Frame {
            place,
            sim,
            header,
            body: Rect::new(content.x, top, content.width, line.y - gap - top),
            message: &mut self.message,
            go: &mut go,
        };
        let mut stays = true;
        match &mut self.page {
            Page::Whiteboard => memory.board.update(ui, frame),
            Page::Printer => memory.printer.update(ui, frame),
            Page::ServerRack(jobs) => jobs.update(ui, frame),
            Page::CoffeeTable => memory.lounge.update(ui, frame),
            Page::Tickets => memory.tickets.update(ui, frame),
            Page::Mail => memory.mails.update(ui, frame),
            Page::Machine(inspector) => stays = inspector.update(ui, frame),
        }
        self.message.draw(ui, line);
        ui.scanlines(case.screen);
        let outside = ui.input.clicked() && !case.outer.contains(ui.input.mouse());
        ui.accept = true;
        closes |= !stays || accept && outside;
        // Escape closes the first window.
        if closes || goes_back && self.trail.is_empty() {
            return Next::Close;
        }
        if goes_back {
            self.go_back(place, memory);
            return Next::Stay;
        }
        match go {
            None => {}
            Some(Go::Chat(agent)) => {
                self.message.clear();
                return Next::Chat(agent);
            }
            Some(go) => self.go(place, memory, go),
        }
        Next::Stay
    }

    /// The same case shows another page. The click of this frame must not use its controls.
    fn go(&mut self, place: &Place, memory: &mut Memory, go: Go) {
        let last = self.trail.last();
        if go == Go::Back || last.is_some_and(|stop| stop.is_at(go)) {
            self.go_back(place, memory);
            return;
        }
        if let Go::Whiteboard(todo) = go
            && let Some(Stop::Whiteboard(_)) = last
            && !memory.board.can_show(todo)
        {
            // The form stays at its to-do, so this is the window before.
            self.go_back(place, memory);
            self.message.error(UNSAVED);
            return;
        }
        self.trail.extend(Stop::leave(&self.page, memory));
        self.message.clear();
        self.page = match go {
            Go::Whiteboard(todo) => {
                if !memory.board.open(todo) {
                    self.message.error(UNSAVED);
                }
                Page::Whiteboard
            }
            Go::Ticket(ticket) => {
                memory.tickets.show(ticket);
                Page::Tickets
            }
            Go::Mail(mail) => {
                memory.mails.show(mail);
                Page::Mail
            }
            Go::Reply(mail) => {
                memory.mails.reply_and_return(place, mail);
                Page::Mail
            }
            Go::File(file) => {
                memory.printer.show(file);
                Page::Printer
            }
            Go::Chat(_) | Go::Back => return,
        };
    }

    /// Show the window before again, as the user left it.
    fn go_back(&mut self, place: &Place, memory: &mut Memory) {
        let Some(stop) = self.trail.pop() else { return };
        // Nobody comes back to this place.
        drop(Stop::leave(&self.page, memory));
        self.message.clear();
        // The entry can be gone since the start of the frame.
        let view = place.floor.view();
        self.page = match stop {
            Stop::Whiteboard(board) => {
                if !memory.board.restore(*board, &view.todos) {
                    self.message.error(UNSAVED);
                }
                Page::Whiteboard
            }
            Stop::Printer(files) => {
                memory.printer.restore(*files, &view.printer);
                Page::Printer
            }
            Stop::Tickets(tickets) => {
                memory.tickets.restore(*tickets, &view.tickets);
                Page::Tickets
            }
            Stop::Mail(mails) => {
                memory.mails.restore(*mails);
                Page::Mail
            }
        };
    }
}
