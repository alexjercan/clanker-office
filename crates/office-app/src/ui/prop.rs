//! The windows of the furniture and of the machines. They have the same case, header and message line.

use office_core::agent::AgentSummary;
use office_core::api::{Command, Outcome};
use office_core::ids::{AgentId, MachineId};
use office_sim::sim::Sim;

use super::canvas::Rect;
use super::computer::Place;
use super::controls::ButtonKind;
use super::files::Files;
use super::inspector::Inspector;
use super::jobs::Jobs;
use super::lounge::Lounge;
use super::todos::Board;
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
}

#[derive(Debug)]
pub enum Page {
    Whiteboard,
    Printer(Files),
    ServerRack(Jobs),
    CoffeeTable,
    Machine(Box<Inspector>),
}

impl Page {
    const fn label(&self) -> &'static str {
        match self {
            Self::Whiteboard => WHITEBOARD,
            Self::Printer(_) => PRINTER,
            Self::ServerRack(_) => SERVER_RACK,
            Self::CoffeeTable => LOUNGE,
            Self::Machine(_) => MACHINE,
        }
    }
}

/// The parts of a window for its page.
pub struct Frame<'a, 'b> {
    pub place: &'a Place<'b>,
    pub sim: &'a Sim,
    pub header: Rect,
    pub body: Rect,
    pub message: &'a mut Message,
}

/// An open window.
#[derive(Debug)]
pub struct Prop {
    page: Page,
    message: Message,
    /// The click that opened the window must not use its controls.
    opening: bool,
}

impl Prop {
    pub fn open(page: Page) -> Self {
        Self {
            page,
            message: Message::default(),
            opening: true,
        }
    }

    pub fn page(&self) -> &Page {
        &self.page
    }

    pub fn message(&self) -> &str {
        self.message.text()
    }

    pub fn is_machine(&self, id: &MachineId) -> bool {
        matches!(&self.page, Page::Machine(inspector) if inspector.machine() == id)
    }

    /// Another thread still reads a file for the window.
    pub fn is_loading(&self) -> bool {
        matches!(&self.page, Page::Printer(files) if files.is_loading())
    }

    /// Call it when the window goes away.
    pub fn close(&self, place: &Place, memory: &mut Memory) {
        if matches!(self.page, Page::CoffeeTable) {
            memory.lounge.close(place.settings);
        }
    }

    /// Draw the window. Returns false if it must close.
    pub fn update(&mut self, ui: &mut Ui, place: &Place, sim: &Sim, memory: &mut Memory) -> bool {
        let accept = ui.accept && !self.opening;
        self.opening = false;
        ui.accept = accept;
        let gap = GAP as f32;
        let mut closes = accept && ui.input.pressed(Key::KEY_ESCAPE);
        if closes && matches!(self.page, Page::Whiteboard) {
            // Escape answers an open question first.
            closes = !memory.board.keep();
        }
        let label = self.page.label();
        let case = ui.case(label, SCREEN_COLUMNS * ui.cell, SCREEN_ROWS * ui.line);
        let content = case.screen.shrink(gap);
        let mut right = content.right();
        let close = ui.from_right(&mut right, content.y, CLOSE);
        closes |= ui.button(CLOSE, "", close, true, ButtonKind::Plain);
        let height = ui.button_height() as f32;
        let header = Rect::new(content.x, content.y, right - content.x, height);
        let top = header.bottom() + gap;
        let line = Rect {
            y: content.bottom() - ui.line as f32,
            height: ui.line as f32,
            ..content
        };
        let frame = Frame {
            place,
            sim,
            header,
            body: Rect::new(content.x, top, content.width, line.y - gap - top),
            message: &mut self.message,
        };
        let mut stays = true;
        match &mut self.page {
            Page::Whiteboard => memory.board.update(ui, frame),
            Page::Printer(files) => files.update(ui, frame),
            Page::ServerRack(jobs) => jobs.update(ui, frame),
            Page::CoffeeTable => memory.lounge.update(ui, frame),
            Page::Machine(inspector) => stays = inspector.update(ui, frame),
        }
        self.message.draw(ui, line);
        ui.scanlines(case.screen);
        let outside = ui.input.clicked() && !case.outer.contains(ui.input.mouse());
        ui.accept = true;
        stays && !closes && !(accept && outside)
    }
}
