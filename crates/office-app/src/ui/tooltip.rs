//! The text next to the pointer: what an employee does, and what a part of the room is for.

use office_core::agent::{AgentSummary, Away, AwayReason, ProcessState, TurnState};
use office_core::api::{AgentView, FloorView};
use office_core::ids::MachineId;
use office_core::job::{JobState, JobView, duration_text};
use office_core::machine::{Bay, MachineStatus};
use office_core::theme::ThemeColors;
use office_core::ticket::TicketHandler;
use office_core::todo::TodoStatus;
use office_sim::map::{Picture, PropKind};
use office_sim::sim::{Sim, Worker};

use super::canvas::{Color, Point, Rect};
use super::clock::{Clock, TimeFormat};
use super::refs::{Reference, Tone, find_job, job_tone, todo_tone};
use super::{MARGIN, PAD, Ui, columns};
use crate::preview::size_text;

const LINES: usize = 12;
const COLUMNS: i32 = 56;
const POINTER_GAP: f32 = 16.0;
/// Leaves space for the title and for the last line.
const LIST_LIMIT: usize = LINES - 2;
/// Of an entry, so that its facts always have space.
const TITLE_ROWS: usize = 4;
const TREE_INDENT: usize = 2;
const TOKENS: u64 = 1000;

#[derive(Clone, Debug, PartialEq, Eq)]
struct Part {
    text: String,
    color: Color,
    is_tag: bool,
}

impl Part {
    /// A tag has half a column on each side.
    fn columns(&self) -> i32 {
        columns(&self.text) + i32::from(self.is_tag)
    }
}

/// The parts have one column between them.
type Line = Vec<Part>;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Tooltip {
    lines: Vec<Line>,
}

/// What the tooltips read.
#[derive(Clone, Copy)]
pub struct Facts<'a> {
    pub floor: &'a FloorView,
    pub sim: &'a Sim,
    pub clock: &'a Clock,
    pub theme: &'a ThemeColors,
    /// The answers to the last message at the coffee table.
    pub meeting: Option<&'a str>,
}

/// When an away agent comes back.
pub fn return_text(away: &Away, clock: &Clock) -> String {
    match away.until {
        Some(until) => format!("Back at {}", clock.text(until, TimeFormat::Message)),
        None => "Manual Return".into(),
    }
}

/// What an agent does now.
pub fn state_text(agent: &AgentSummary) -> &'static str {
    match (agent.process, agent.turn) {
        _ if agent.away.is_some() => "Away",
        (ProcessState::Failed, _) => "CLI failed",
        _ if agent.waiting => "Has a question for you",
        (ProcessState::Starting, _) => "Starting CLI",
        (_, TurnState::Active) => "Working",
        (_, TurnState::Cancelling) => "Cancelling...",
        (_, TurnState::Redirecting) => "Redirecting...",
        (_, TurnState::Compacting) => "Compacting",
        _ if agent.background_active > 0 => "Waits for a background job",
        (ProcessState::Sleeping, TurnState::Idle) => "Sleeping",
        (ProcessState::Running, TurnState::Idle) => "Idle",
    }
}

/// The state of a job for the user.
pub fn job_state(job: &JobView) -> &'static str {
    match job.state {
        JobState::Queued => "queued",
        JobState::Starting => "starting",
        JobState::Running => "running",
        JobState::Cancelling => "stopping",
        JobState::TimingOut => "timing out",
        JobState::Finishing => "finishing",
        JobState::Exited if job.exit_code == Some(0) => "done",
        JobState::Exited | JobState::Failed => "failed",
        JobState::Cancelled => "stopped",
        JobState::TimedOut => "timed out",
        JobState::Terminated => "terminated",
    }
}

/// The time that a job runs, or ran. Empty if it did not start.
pub fn job_duration(job: &JobView, clock: &Clock) -> String {
    let since = |start: i64| clock.now.saturating_sub(start).max(0).unsigned_abs() * 1000;
    let running = job.started_at.filter(|_| job.state.is_active()).map(since);
    job.duration_ms
        .or(running)
        .map(duration_text)
        .unwrap_or_default()
}

const MAIL: &str = "Mail";
const UNREAD: &str = "Unread";
const ARCHIVED: &str = "Archived";

pub fn prop_name(kind: &PropKind) -> &'static str {
    match kind {
        PropKind::Desk(_) => "Desk",
        PropKind::Whiteboard => "Whiteboard",
        PropKind::ServerRack => "Server rack",
        PropKind::Printer => "Printer",
        PropKind::Tv => "TV",
        PropKind::GitStation => "Git & GitHub",
        PropKind::WaterDispenser => "Water dispenser",
        PropKind::Fridge => "Fridge",
        PropKind::Kitchenette(_) => "Kitchenette",
        PropKind::SnackMachine => "Snack machine",
        PropKind::Table => "Table",
        PropKind::Elevator => "Elevator",
        PropKind::Sofa(_) => "Sofa",
        PropKind::Beanbag(_) => "Beanbag",
        PropKind::CoffeeTable => "Coffee table",
        PropKind::Counter(_) => "Counter",
        PropKind::Bookshelf => "Bookshelf",
        PropKind::Planter => "Planter",
        PropKind::Plant => "Plant",
        PropKind::Lamp => "Lamp",
        PropKind::Window => "Window",
        PropKind::Clock => "Clock",
        PropKind::Dartboard => "Dartboard",
        PropKind::Picture(Picture::Shelf) => "Pictures",
        PropKind::Picture(_) => "Picture",
        PropKind::Partition(_) => "Wall",
        PropKind::Machine(..) => "Machine",
    }
}

/// The reason of a sleep, a failure or an away time, cut into rows at spaces.
fn split(mut text: &str) -> Vec<String> {
    let mut rows = Vec::new();
    text = text.trim_start_matches(' ');
    while !text.is_empty() {
        let mut end = text.len();
        if columns(text) > COLUMNS {
            let limit = text.char_indices().nth(COLUMNS as usize);
            let limit = limit.map_or(text.len(), |(at, _)| at);
            let has_space = text[limit..].starts_with(' ');
            let space = text[..limit].rfind(' ').filter(|at| *at > 0);
            end = if has_space {
                limit
            } else {
                space.unwrap_or(limit)
            };
        }
        rows.push(text[..end].to_owned());
        text = text[end..].trim_start_matches(' ');
    }
    rows
}

impl Tooltip {
    pub fn is_empty(&self) -> bool {
        self.lines.is_empty()
    }

    pub fn text(&self) -> String {
        let text = |line: &Line| {
            let parts: Vec<_> = line.iter().map(|part| part.text.as_str()).collect();
            parts.join(" ")
        };
        let lines: Vec<_> = self.lines.iter().map(text).collect();
        lines.join("\n")
    }

    fn line(&mut self, color: Color, text: impl Into<String>) {
        self.parts(vec![Part {
            text: text.into(),
            color,
            is_tag: false,
        }]);
    }

    fn parts(&mut self, parts: Line) {
        if self.lines.len() < LINES {
            self.lines.push(parts);
        }
    }

    /// Facts next to each other, without the empty ones. A long line continues in the next one.
    fn facts(&mut self, facts: impl IntoIterator<Item = Part>) {
        let (mut line, mut used) = (Line::new(), 0);
        for part in facts {
            let width = part.columns();
            if part.text.is_empty() {
                continue;
            }
            if used > 0 && used + 1 + width > COLUMNS {
                self.parts(std::mem::take(&mut line));
                used = 0;
            }
            used += width + i32::from(used > 0);
            line.push(part);
        }
        if !line.is_empty() {
            self.parts(line);
        }
    }

    /// The card of an entry that a text names. It is empty if the entry is gone.
    pub fn reference(
        floor: &FloorView,
        clock: &Clock,
        theme: &ThemeColors,
        reference: Reference,
    ) -> Self {
        let mut card = Self::default();
        card.entry(floor, clock, theme, reference);
        card
    }

    fn entry(
        &mut self,
        floor: &FloorView,
        clock: &Clock,
        theme: &ThemeColors,
        reference: Reference,
    ) -> Option<()> {
        let label = reference.label();
        let part = |color: Color, text: &str| Part {
            text: text.to_owned(),
            color,
            is_tag: false,
        };
        let fact = |text: &str| part(theme.text, text);
        let state = |tone: Tone, text: &str| {
            let color = match tone {
                Tone::Plain => theme.text,
                Tone::Active => theme.run_text,
                Tone::Good => theme.ok_text,
                Tone::Bad => theme.err_text,
            };
            part(color, text)
        };
        let mut title = |text: &str| {
            let mut rows = split(&format!("{label} {text}"));
            if rows.len() > TITLE_ROWS {
                // The window cuts this row.
                let rest = rows.split_off(TITLE_ROWS - 1).join(" ");
                rows.push(rest);
            }
            for row in rows {
                self.line(theme.heading, row);
            }
        };
        let time = |at: i64| clock.text(at, TimeFormat::Letter);
        match reference {
            Reference::Todo(id) => {
                let record = &floor.todos.get(id)?.record;
                title(&record.title);
                let agent = record.assigned_to.and_then(|agent| floor.agent(agent));
                self.facts([
                    state(todo_tone(record.status), record.status.label()),
                    fact(record.priority.label()),
                    fact(agent.map_or("", |agent| &agent.summary.name)),
                ]);
                self.facts(record.tags.iter().map(|tag| Part {
                    is_tag: true,
                    ..fact(tag)
                }));
            }
            Reference::Ticket(id) => {
                let view = floor.tickets.get(id)?;
                title(&view.ticket.title);
                let origin = view.ticket.source.label();
                self.facts([fact(view.status.label()), fact(origin)]);
            }
            Reference::Mail(id) => {
                let mail = &floor.mails.get(id)?.mail;
                title(&mail.subject);
                let last = mail.last();
                self.facts([
                    fact(last.author.label()),
                    part(theme.muted, &time(last.at)),
                    fact(if mail.unread { UNREAD } else { "" }),
                    fact(if mail.archived { ARCHIVED } else { "" }),
                ]);
            }
            Reference::File(id) => {
                let file = &floor.printer.get(id)?.file;
                title(&file.name);
                self.facts([fact(&size_text(file.size)), fact(file.owner.label())]);
            }
            Reference::Job(agent, id) => {
                let job = find_job(floor, agent, id)?;
                title(&job.command_line());
                self.facts([
                    state(job_tone(job), job_state(job)),
                    fact(&job_duration(job, clock)),
                    fact(floor.agent(agent).map_or("", |agent| &agent.summary.name)),
                ]);
            }
        }
        Some(())
    }

    fn hidden(&mut self, theme: &ThemeColors, count: usize) {
        if count > 0 {
            self.line(theme.muted, format!("+{count} more"));
        }
    }

    /// The state of an agent. If it is away or its CLI failed, also the reason, on as many lines as it
    /// needs.
    fn state(&mut self, facts: &Facts, agent: &AgentSummary) {
        let theme = facts.theme;
        let failed = agent.process == ProcessState::Failed;
        let works = agent.process == ProcessState::Starting
            || agent.turn.is_busy()
            || agent.background_active > 0;
        let color = if agent.away.is_some() || failed || agent.waiting {
            theme.heading
        } else if works {
            theme.accent_border
        } else {
            theme.muted
        };
        self.line(color, state_text(agent));
        let mut reason = agent.status.as_str();
        if let Some(away) = &agent.away {
            self.line(theme.text, return_text(away, facts.clock));
            let has_status = away.reason == AwayReason::StartFailed && failed && !reason.is_empty();
            if has_status {
                self.line(theme.text, away.reason_text());
            } else {
                reason = away.reason_text();
            }
        } else if !failed {
            return;
        }
        for row in split(reason) {
            self.line(theme.text, row);
        }
    }

    pub fn agent(facts: &Facts, worker: &Worker) -> Self {
        let (theme, agent) = (facts.theme, &worker.info);
        let mut tooltip = Self::default();
        tooltip.line(theme.heading, &agent.name);
        tooltip.state(facts, agent);
        if agent.acting_lead {
            tooltip.line(theme.text, "Temporary lead");
        }
        let boss = agent.reporting_to.and_then(|id| facts.sim.worker(id));
        let boss = boss.map_or("you", |boss| &boss.info.name);
        tooltip.line(theme.text, format!("Reports to {boss}"));
        let config = &agent.config;
        tooltip.line(
            theme.muted,
            format!(
                "{}, {}, {}",
                config.harness().id(),
                config.model(),
                config.thinking().id()
            ),
        );
        tooltip
    }

    pub fn prop(facts: &Facts, kind: &PropKind) -> Self {
        let theme = facts.theme;
        let mut tooltip = Self::default();
        match kind {
            PropKind::Desk(desk) => tooltip.desk(facts, desk.get()),
            PropKind::Whiteboard => tooltip.whiteboard(facts),
            PropKind::ServerRack => tooltip.server_rack(facts),
            PropKind::Machine(_, bay) if *bay == Bay::TICKETS => {
                tooltip.tickets(facts);
                return tooltip;
            }
            PropKind::Machine(_, bay) if *bay == Bay::MAIL => {
                tooltip.line(theme.heading, MAIL.to_owned());
                return tooltip;
            }
            PropKind::Machine(id, _) => tooltip.machine(facts, id),
            _ => {
                let mut name = prop_name(kind).to_owned();
                if matches!(kind, PropKind::Elevator) {
                    name = format!("{name} - F{} | Switch floor", facts.floor.floor);
                }
                tooltip.line(theme.heading, name);
            }
        }
        let hint = match kind {
            PropKind::Clock => {
                let minutes = facts.clock.day_seconds() / 60;
                let time = format!("{:02}:{:02}", minutes / 60, minutes % 60);
                tooltip.line(theme.text, time);
                "Click for the settings"
            }
            PropKind::CoffeeTable => {
                if let Some(meeting) = facts.meeting {
                    tooltip.line(theme.text, meeting);
                }
                "Click for the team, a retro, or an all-hands"
            }

            _ => return tooltip,
        };
        tooltip.line(theme.muted, hint);
        tooltip
    }

    fn desk(&mut self, facts: &Facts, number: u8) {
        let theme = facts.theme;
        let mut workers = facts.sim.workers();
        let Some(worker) = workers.find(|worker| worker.info.desk.get() == number) else {
            self.line(theme.heading, format!("Desk {number}"));
            self.line(theme.muted, "Free");
            return;
        };
        let agent = &worker.info;
        self.line(theme.heading, format!("Desk {number}: {}", agent.name));
        self.state(facts, agent);
        let (mut current, mut pending) = (None, 0);
        for todo in facts.floor.todos.walk() {
            if todo.record.assigned_to != Some(agent.id) {
                continue;
            }
            match todo.record.status {
                // The last one is the deepest subtask.
                TodoStatus::InProgress => current = Some(todo),
                TodoStatus::Pending => pending += 1,
                TodoStatus::Completed | TodoStatus::Blocked | TodoStatus::Cancelled => {}
            }
        }
        let plural = |count| if count == 1 { "" } else { "s" };
        if let Some(todo) = current {
            let text = format!("Works on #{} {}", todo.id(), todo.record.title);
            self.line(theme.text, text);
        }
        if pending > 0 {
            let text = format!("{pending} more to-do{}", plural(pending));
            self.line(theme.text, text);
        }
        if current.is_none() && pending == 0 {
            self.line(theme.muted, "No to-dos");
        }
        let jobs = agent.background_active;
        if jobs > 0 {
            self.line(theme.text, format!("{jobs} background job{}", plural(jobs)));
        }
        let capacity = agent.context.capacity;
        if let Some(used) = agent.context.used.filter(|_| capacity > 0) {
            let (percent, capacity) = (used * 100 / capacity, capacity / TOKENS);
            let text = format!("Context: {percent}% of {capacity}k tokens");
            self.line(theme.muted, text);
        }
    }

    fn whiteboard(&mut self, facts: &Facts) {
        let (theme, todos) = (facts.theme, &facts.floor.todos);
        if todos.is_empty() {
            self.line(theme.heading, "To-dos");
            self.line(theme.muted, "The board is empty");
            return;
        }
        let progress = todos.progress();
        let title = format!("To-dos: {} of {} done", progress.completed, progress.total);
        self.line(theme.heading, title);
        let mut count = 0;
        for todo in todos.walk() {
            let color = match todo.record.status {
                TodoStatus::Completed | TodoStatus::Cancelled => continue,
                TodoStatus::InProgress => theme.text,
                TodoStatus::Blocked => theme.heading,
                TodoStatus::Pending => theme.muted,
            };
            count += 1;
            if count > LIST_LIMIT {
                continue;
            }
            let worker = todo.record.assigned_to.and_then(|id| facts.sim.worker(id));
            let name = worker.map_or(String::new(), |worker| format!("{}, ", worker.info.name));
            let text = format!(
                "{:indent$}#{} {}: {name}{}",
                "",
                todo.id(),
                todo.record.status.label(),
                todo.record.title,
                indent = TREE_INDENT * todo.depth as usize
            );
            self.line(color, text);
        }
        self.hidden(theme, count.saturating_sub(LIST_LIMIT));
        if count == 0 {
            self.line(theme.muted, "All work is done");
        }
    }

    fn server_rack(&mut self, facts: &Facts) {
        let theme = facts.theme;
        self.line(theme.heading, "Background jobs");
        let jobs = |active: bool| {
            let agents = facts.sim.workers();
            let agents = agents.filter_map(|worker| facts.floor.agent(worker.info.id));
            agents.flat_map(move |agent: &AgentView| {
                let name = agent.summary.name.as_str();
                let jobs = agent.jobs.iter().map(move |job| (name, job));
                jobs.filter(move |(_, job)| job.state.is_active() == active)
            })
        };
        let mut count = 0;
        // Active jobs first.
        for (name, job) in jobs(true).chain(jobs(false)) {
            count += 1;
            if count > LIST_LIMIT {
                continue;
            }
            let color = if job.state.is_active() {
                theme.text
            } else {
                theme.muted
            };
            let mut state = job_state(job).to_owned();
            let duration = job_duration(job, facts.clock);
            if !duration.is_empty() {
                state = format!("{state}, {duration}");
            }
            let command = job.command_line();
            self.line(color, format!("{name}, {state}: {command}"));
        }
        self.hidden(theme, count.saturating_sub(LIST_LIMIT));
        if count == 0 {
            self.line(theme.muted, "No jobs");
        }
    }

    fn tickets(&mut self, facts: &Facts) {
        let (theme, tickets) = (facts.theme, &facts.floor.tickets);
        self.line(theme.heading, "Tickets");
        let agent = tickets.handler_agent.and_then(|id| facts.floor.agent(id));
        let name = agent.map(|agent| agent.summary.name.as_str());
        self.line(
            theme.text,
            match (name, tickets.handler) {
                (None, _) => "Goes to nobody".to_owned(),
                (Some(name), TicketHandler::TeamLead) => format!("Goes to {name} (team lead)"),
                (Some(name), _) => format!("Goes to {name}"),
            },
        );
    }

    fn machine(&mut self, facts: &Facts, id: &MachineId) {
        let theme = facts.theme;
        let machines = &facts.floor.machines.machines;
        // The room can be one frame older than the list.
        let Some(machine) = machines.iter().find(|machine| machine.id == *id) else {
            return;
        };
        self.line(theme.heading, &machine.name);
        let color = match machine.status {
            MachineStatus::NeedsApproval | MachineStatus::Failed(_) => theme.heading,
            MachineStatus::Starting => theme.accent_border,
            MachineStatus::Ready => theme.text,
            MachineStatus::Refused => theme.muted,
        };
        self.line(color, machine.status.label());
        if let MachineStatus::Failed(error) = &machine.status {
            for row in split(error) {
                self.line(theme.text, row);
            }
        }
        self.line(theme.muted, "Click for the machine");
    }
}

fn keep_inside(value: f32, size: f32, limit: i32) -> f32 {
    let margin = MARGIN as f32;
    value.min(limit as f32 - margin - size).max(margin)
}

impl Ui {
    /// Draw a tooltip next to a point. Returns its area.
    pub fn tooltip(&mut self, tooltip: &Tooltip, at: Point) -> Rect {
        if tooltip.is_empty() {
            return Rect::default();
        }
        let limit = ((self.width - 2 * (MARGIN + PAD)) / self.cell).min(COLUMNS);
        let widest = tooltip.lines.iter().map(|line| {
            let parts = line.iter().map(Part::columns);
            parts.sum::<i32>() + line.len() as i32 - 1
        });
        let widest = widest.max();
        let columns = widest.unwrap_or(0).min(limit);
        let width = (columns * self.cell + 2 * PAD) as f32;
        let height = (tooltip.lines.len() as i32 * self.line + 2 * PAD) as f32;
        // Below the pointer, or above it when there is no space.
        let below = at.y + POINTER_GAP;
        let y = if below + height <= (self.height - MARGIN) as f32 {
            below
        } else {
            at.y - POINTER_GAP - height
        };
        let area = Rect::new(
            keep_inside(at.x + POINTER_GAP, width, self.width),
            keep_inside(y, height, self.height),
            width,
            height,
        );
        self.panel(area, self.theme.border);
        let (x, y) = (area.x as i32 + PAD, area.y as i32 + PAD);
        for (i, line) in (0..).zip(&tooltip.lines) {
            let (y, mut used) = (y + i * self.line, 0);
            for part in line {
                let (x, width) = (x + used * self.cell, part.columns().min(columns - used));
                if part.is_tag {
                    let inset = (self.line - self.size) / 2;
                    let height = self.line - 2 * inset;
                    let area = Rect::at(x, y + inset, width * self.cell, height);
                    let (border, fill) = (self.theme.border, self.theme.input);
                    self.small_box(area, border, fill);
                    self.text(&part.text, x + self.cell / 2, y, width - 1, part.color);
                } else {
                    self.text(&part.text, x, y, width, part.color);
                }
                used += width + 1;
            }
        }
        area
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_row_ends_between_two_letters() {
        let limit = COLUMNS as usize;
        let (full, short) = ("a".repeat(limit), "a".repeat(limit - 1));
        // The letter with two bytes is the first one that has no space.
        assert_eq!(split(&format!("{full}\u{e9}bb")), [&full, "\u{e9}bb"]);
        // It is the last one of the row, or of the text.
        let row = format!("{short}\u{e9}");
        assert_eq!(split(&format!("{row}bb")), [&row, "bb"]);
        assert_eq!(split(&row), [row.as_str()]);
        assert_eq!(split(&format!("{full}\u{e9}")), [&full, "\u{e9}"]);
        // A space there also ends the row.
        assert_eq!(split(&format!("a {} \u{e9}", &full[2..])).len(), 2);
    }
}
