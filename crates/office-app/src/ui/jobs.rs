//! The server rack: the saved commands of the user, the background jobs of all agents, and the output of one
//! of them.

use std::sync::mpsc::Receiver;

use office_core::agent::AgentSummary;
use office_core::api::Command;
use office_core::ids::{AgentId, CommandId, JobId};
use office_core::job::{JobOutput, JobState, JobView, duration_text};
use office_core::rack::{CommandRow, JobKey, RackJob, command_line};
use office_core::todo::TodoPriority;

use super::canvas::{Color, Rect};
use super::clock::{Clock, TimeFormat};
use super::command::{Act as FormAct, Form, is_low, is_narrow, load_label, scaled, timeout_label};
use super::computer::Place;
use super::controls::{ButtonKind, FIELD_PAD, ListState};
use super::editor::Editor;
use super::files::{LIST_PERCENT, OWNER_COLUMNS, TIME_COLUMNS};
use super::load::poll;
use super::prop::{Frame, Message, agents_by_desk, draw_back};
use super::question::{Decision, Question};
use super::todos::UNSAVED;
use super::tooltip::{job_duration, job_state};
use super::{GAP, Ui, columns};

const DOT: i32 = 6;
const STOP: &str = "Stop";
const DELETE: &str = "\u{d7} Delete";
const EMPTY: &str = "No agent has a background job.";
const CUT_START: &str = "(The start of the output is not available.)\n";
const NOT_STARTED: &str = "Not started";
const OUTPUT: &str = "Output";
const JOB: &str = "Job";
const COMMANDS: &str = "Commands";
const COMMAND: &str = "Command";
const ADD: &str = "+ Add";
const START: &str = "Start command";
const STOP_COMMAND: &str = "Stop command";
const EDIT: &str = "Edit";
const DELETE_COMMAND: &str = "Delete";
/// The visible rows of the saved commands. The jobs get the rest of the height.
const COMMAND_ROWS: i32 = 4;
const LOW_COMMAND_ROWS: i32 = 2;
/// Of the description of a job, so that it cannot hide the output.
const DESCRIPTION_ROWS: usize = 3;
/// Of the name of a value in the details of a command.
const NAME_COLUMNS: i32 = 9;
/// With less columns, the window shows the lists or the details.
const WIDE_COLUMNS: i32 = 92;
const TO_JOBS: &str = "Jobs";
/// In a narrow window, the description and the command have this part of the height.
const NARROW_PART: i32 = 6;

/// The jobs and the saved commands of the floor now.
struct Rack {
    jobs: Vec<RackJob>,
    commands: Vec<CommandRow>,
    /// Why the saved commands are not readable.
    problem: Option<String>,
}

impl Rack {
    fn read(place: &Place) -> Self {
        let (commands, problem) = match place.floor.rack_commands() {
            Ok(commands) => (commands, None),
            Err(problem) => (Vec::new(), Some(problem)),
        };
        Self {
            jobs: place.floor.rack_jobs(),
            commands,
            problem,
        }
    }
}

/// An act that ends on another thread.
#[derive(Debug)]
enum Act {
    Start(Option<Receiver<Result<JobId, String>>>),
    Delete(CommandId, Option<Receiver<Result<(), String>>>),
}

#[derive(Clone, Copy)]
struct Row<'a> {
    agent: &'a AgentSummary,
    job: &'a JobView,
    /// What the queue knows about the job.
    entry: Option<&'a RackJob>,
}

impl Row<'_> {
    /// The start, or the time when the job got its place in the queue.
    fn since(&self) -> Option<i64> {
        let queued = self.entry.and_then(|entry| entry.queued_at);
        self.job.started_at.or(queued)
    }
}

/// Active jobs first, and the last start first in both groups. Jobs that did not start are last.
fn rows<'a>(place: &Place<'a>, rack: &'a Rack) -> Vec<Row<'a>> {
    let mut rows: Vec<Row> = Vec::new();
    for agent in agents_by_desk(place) {
        if let Some(view) = place.view.agent(agent.id) {
            rows.extend(view.jobs.iter().map(|job| {
                let key = JobKey {
                    agent: Some(agent.id),
                    id: job.id,
                };
                let mut entries = rack.jobs.iter();
                let entry = entries.find(|entry| entry.key == key);
                Row { agent, job, entry }
            }));
        }
    }
    rows.sort_by_key(|row| {
        let Row { agent, job, .. } = row;
        let is_active = job.state.is_active();
        // In the same second: by desk, and the newest job of an agent first.
        let newest = |at: i64| std::cmp::Reverse(at);
        (
            !is_active,
            newest(row.since().unwrap_or(0)),
            agent.desk,
            std::cmp::Reverse(job.id),
        )
    });
    rows
}

/// The state and the duration, or what the job waits for. A job without a time has only a state.
fn progress(row: &Row, clock: &Clock) -> String {
    let job = row.job;
    let mut duration = job_duration(job, clock);
    if job.state == JobState::Queued {
        let entry = row.entry;
        if let Some(name) = entry.and_then(|entry| entry.waits_for.as_deref()) {
            return format!("waits for {name}");
        }
        if let Some(at) = entry.and_then(|entry| entry.queued_at) {
            let seconds = clock.now.saturating_sub(at).max(0).unsigned_abs();
            duration = duration_text(seconds * 1000);
        }
    }
    let state = job_state(job);
    if duration.is_empty() {
        state.to_owned()
    } else {
        format!("{state} {duration}")
    }
}

/// The start, and the end of a finished job.
fn times(row: &Row, clock: &Clock) -> String {
    let job = row.job;
    let text = |at: Option<i64>| clock.text(at.unwrap_or(0), TimeFormat::Full);
    let start = text(row.since());
    if start.is_empty() {
        NOT_STARTED.to_owned()
    } else if job.started_at.is_none() {
        format!("Queued {start}")
    } else if job.state.is_active() {
        format!("Started {start}")
    } else {
        format!("Started {start}, ended {}", text(job.ended_at))
    }
}

/// The job of a command that runs or waits now, or its last one.
#[derive(Clone, Copy)]
struct Run<'a> {
    job: &'a JobView,
    waits_for: Option<&'a str>,
    /// The output of a job that ended.
    output: Option<&'a JobOutput>,
}

impl<'a> Run<'a> {
    fn of(command: &'a CommandRow, rack: &'a Rack) -> Option<Self> {
        let last = command.active.iter().max();
        let entry = last.and_then(|id| {
            let key = JobKey {
                agent: None,
                id: *id,
            };
            rack.jobs.iter().find(|entry| entry.key == key)
        });
        if let Some(entry) = entry {
            return Some(Self {
                job: &entry.job,
                waits_for: entry.waits_for.as_deref(),
                output: None,
            });
        }
        let result = command.result.as_ref()?;
        Some(Self {
            job: &result.job,
            waits_for: None,
            output: Some(&result.output),
        })
    }

    fn label(&self) -> String {
        match self.job.state {
            JobState::Queued => match self.waits_for {
                Some(name) => format!("Waits for {name}"),
                None => "Queued".into(),
            },
            JobState::Starting => "Starting".into(),
            JobState::Running => "Running".into(),
            JobState::Cancelling => "Stopping".into(),
            JobState::TimingOut => "Timing out".into(),
            JobState::Finishing => "Finishing".into(),
            JobState::Exited => match self.job.exit_code {
                Some(code) => format!("Exited {code}"),
                None => "Exited".into(),
            },
            JobState::Terminated => "Terminated".into(),
            JobState::Cancelled => "Stopped".into(),
            JobState::TimedOut => "Timed out".into(),
            JobState::Failed => "Failed".into(),
        }
    }

    fn color(&self, ui: &Ui) -> Color {
        let theme = &ui.theme;
        match self.job.state {
            JobState::Queued => theme.run_text,
            JobState::Starting | JobState::Running => theme.ok_text,
            JobState::Exited if self.job.exit_code == Some(0) => theme.muted,
            JobState::Exited | JobState::Terminated | JobState::TimedOut | JobState::Failed => {
                theme.err_text
            }
            JobState::Cancelling
            | JobState::TimingOut
            | JobState::Finishing
            | JobState::Cancelled => theme.muted,
        }
    }
}

/// The square at the start of a row.
fn draw_dot(ui: &mut Ui, job: &JobView, row: Rect) {
    let is_good = job.state == JobState::Exited && job.exit_code == Some(0);
    let theme = &ui.theme;
    let dot = if job.state.is_active() {
        theme.heading
    } else if is_good {
        theme.led
    } else {
        theme.danger_border
    };
    let x = row.x as i32 + ui.cell / 2;
    let y = (row.y + (row.height - DOT as f32) / 2.0) as i32;
    ui.fill(Rect::at(x, y, DOT, DOT), dot);
}

/// What the right side shows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Choice {
    Command(CommandId),
    Job(AgentId, JobId),
}

/// The state of the open rack.
#[derive(Debug)]
pub struct Jobs {
    /// `None` is the first job, or the first command if there is no job.
    selected: Option<Choice>,
    /// In a narrow window, the details have the complete page.
    is_open: bool,
    commands: ListState,
    list: ListState,
    /// The question before the deletion of a command.
    deletes: Option<CommandId>,
    acts: Vec<Act>,
    viewer: Editor,
    follow: bool,
    /// Scroll the list to the selected job.
    reveals: bool,
    output: String,
    /// The job of a command and the revision, or only the revision of the job of an agent.
    revision: Option<(JobId, u64)>,
}

impl Default for Jobs {
    fn default() -> Self {
        Self {
            selected: None,
            is_open: false,
            commands: ListState::default(),
            list: ListState::default(),
            deletes: None,
            acts: Vec::new(),
            viewer: Editor::default(),
            follow: true,
            reveals: false,
            output: String::new(),
            revision: None,
        }
    }
}

impl Jobs {
    /// The rack with one job.
    pub fn at(agent: AgentId, job: JobId) -> Self {
        Self {
            selected: Some(Choice::Job(agent, job)),
            reveals: true,
            is_open: true,
            ..Self::default()
        }
    }

    pub fn selected(&self) -> Option<(AgentId, JobId)> {
        match self.selected {
            Some(Choice::Job(agent, job)) => Some((agent, job)),
            _ => None,
        }
    }

    /// Escape goes back one step in the window. Returns false if the window must close.
    pub fn keep(&mut self, form: &mut Option<Form>) -> bool {
        if self.deletes.is_some() || form.as_ref().is_some_and(Form::has_menu) {
            // They read the key themselves.
            return true;
        }
        form.take().is_some() || std::mem::take(&mut self.is_open)
    }

    fn select(&mut self, choice: Choice) {
        if self.selected != Some(choice) {
            *self = Self {
                selected: Some(choice),
                is_open: self.is_open,
                commands: self.commands,
                list: self.list,
                acts: std::mem::take(&mut self.acts),
                ..Self::default()
            };
        }
    }

    /// `form` stays when the window closes, so that no text gets lost.
    pub fn update(&mut self, ui: &mut Ui, frame: Frame, form: &mut Option<Form>) {
        let Frame {
            place,
            header,
            body,
            message,
            ..
        } = frame;
        self.poll(form, message);
        let rack = &Rack::read(place);
        let rows = rows(place, rack);
        let accept = ui.accept;
        // The click that opens the question does not answer it.
        let asks = self.deletes.is_some();
        ui.accept = accept && !asks;
        self.check_selection(&rows, rack);
        // An open list of the form gets the input alone.
        let page_accept = ui.accept;
        ui.accept = page_accept && !form.as_ref().is_some_and(Form::has_menu);
        let narrow = is_narrow(ui, body, WIDE_COLUMNS);
        self.is_open &= narrow;
        if narrow && (self.is_open || form.is_some()) {
            ui.accept = page_accept;
            self.draw_alone(ui, place, (rack, &rows), (header, body), form, message);
            self.finish(ui, place, rack, (header, body), message, (accept, asks));
            return;
        }
        if narrow {
            // The list has the keys, not the hidden output.
            self.viewer.focused = false;
        }
        let percent = if narrow { 100.0 } else { LIST_PERCENT };
        let left = Rect {
            width: (body.width * percent / 100.0).trunc(),
            ..body
        };
        let before = self.selected;
        let mut clicked = self.draw_commands(ui, place, rack, (header, left), form, message);
        let shown = if is_low(ui, body) {
            LOW_COMMAND_ROWS
        } else {
            COMMAND_ROWS
        };
        let b = ui.border;
        let top = left.y + (shown * (ui.button_height() + 2 * b) + 2 * b + GAP) as f32;
        let jobs = Rect::new(left.x, top, left.width, left.bottom() - top);
        clicked = self.draw_jobs(ui, place, &rows, jobs, message).or(clicked);
        // The arrows can also change the selection.
        let next = clicked.or(self.selected.filter(|next| Some(*next) != before));
        ui.accept = page_accept;
        if let Some(choice) = next {
            if form.as_ref().is_some_and(Form::is_changed) {
                self.selected = before;
                message.error(UNSAVED);
            } else {
                *form = None;
                self.selected = before;
                self.select(choice);
            }
        }
        if !narrow {
            let x = left.right() + (2 * GAP) as f32;
            let area = Rect::new(x, body.y, body.right() - x, body.height);
            let row = Rect {
                x,
                width: header.right() - x,
                ..header
            };
            if form.is_none()
                || self.update_form(ui, place, rack, (row, area, false), form, message)
            {
                self.draw_right(ui, place, (rack, &rows), (None, area), form);
            }
        }
        self.finish(ui, place, rack, (header, body), message, (accept, asks));
    }

    /// The form or the details in a narrow window.
    fn draw_alone(
        &mut self,
        ui: &mut Ui,
        place: &Place,
        (rack, rows): (&Rack, &[Row]),
        (mut header, body): (Rect, Rect),
        form: &mut Option<Form>,
        message: &mut Message,
    ) {
        if form.is_some() {
            if !self.update_form(ui, place, rack, (header, body, true), form, message) {
                return;
            }
            self.is_open = true;
        }
        let goes_back = draw_back(ui, TO_JOBS, &mut header);
        self.draw_right(ui, place, (rack, rows), (Some(header), body), form);
        self.is_open = !goes_back;
    }

    /// Returns true if the command is saved. Its details take the place of the form.
    fn update_form(
        &mut self,
        ui: &mut Ui,
        place: &Place,
        rack: &Rack,
        (header, area, narrow): (Rect, Rect, bool),
        form: &mut Option<Form>,
        message: &mut Message,
    ) -> bool {
        let Some(open) = form else { return false };
        let command = open.command;
        let is_active = rack
            .commands
            .iter()
            .any(|row| Some(row.command.id) == command && !row.active.is_empty());
        match open.update(ui, place, (header, area), narrow, is_active, message) {
            Some(FormAct::Cancel) => *form = None,
            Some(FormAct::AskDelete) => self.deletes = command,
            Some(FormAct::Saved(command)) => {
                *form = None;
                self.select(Choice::Command(command));
                return true;
            }
            None => {}
        }
        false
    }

    /// The question and the problem are in front of the page.
    fn finish(
        &mut self,
        ui: &mut Ui,
        place: &Place,
        rack: &Rack,
        (header, body): (Rect, Rect),
        message: &mut Message,
        (accept, asks): (bool, bool),
    ) {
        ui.accept = accept;
        if asks {
            self.ask_delete(ui, place, rack, (header, body), message);
        }
        if let Some(problem) = &rack.problem
            && message.text().is_empty()
        {
            message.error(problem);
        }
    }

    /// The answers for the commands that start and go.
    fn poll(&mut self, form: &mut Option<Form>, message: &mut Message) {
        self.acts.retain_mut(|act| {
            let answer = match act {
                Act::Start(waits) => poll(waits).map(|answer| answer.map(|_| None)),
                Act::Delete(command, waits) => {
                    poll(waits).map(|answer| answer.map(|()| Some(*command)))
                }
            };
            match answer {
                None => return true,
                Some(Ok(deleted)) => {
                    message.clear();
                    let shown = form.as_ref().and_then(|form| form.command);
                    if deleted.is_some() && deleted == shown {
                        *form = None;
                    }
                }
                Some(Err(problem)) => message.error(problem),
            }
            false
        });
    }

    /// Select another row if the selected one is gone.
    fn check_selection(&mut self, rows: &[Row], rack: &Rack) {
        let is_there = |choice: &Choice| match *choice {
            Choice::Job(agent, job) => rows
                .iter()
                .any(|row| row.agent.id == agent && row.job.id == job),
            Choice::Command(command) => rack.commands.iter().any(|row| row.command.id == command),
        };
        if self.selected.as_ref().is_some_and(is_there) {
            return;
        }
        let job = rows
            .first()
            .map(|row| Choice::Job(row.agent.id, row.job.id));
        let command = || Some(Choice::Command(rack.commands.first()?.command.id));
        match job.or_else(command) {
            Some(choice) => {
                self.is_open &= self.selected.is_none();
                self.select(choice);
            }
            None => {
                self.is_open = false;
                self.selected = None;
            }
        }
    }

    fn ask_delete(
        &mut self,
        ui: &mut Ui,
        place: &Place,
        rack: &Rack,
        (header, body): (Rect, Rect),
        message: &mut Message,
    ) {
        let Some(command) = self.deletes else {
            return;
        };
        let mut commands = rack.commands.iter();
        let Some(row) = commands.find(|row| row.command.id == command) else {
            self.deletes = None;
            return;
        };
        let question = Question {
            text: &format!("Delete {}?", row.command.name),
            values: &[],
            yes: DELETE_COMMAND,
            kind: ButtonKind::DangerSolid,
        };
        let page = page_area(ui, header, body);
        match ui.question(&question, page) {
            Some(Decision::Yes) => {
                self.deletes = None;
                message.clear();
                let waits = place.floor.delete_command(command);
                self.acts.push(Act::Delete(command, Some(waits)));
            }
            Some(Decision::No) => self.deletes = None,
            None => {}
        }
    }

    /// The saved commands with their heading. Returns the command of a click.
    fn draw_commands(
        &mut self,
        ui: &mut Ui,
        place: &Place,
        rack: &Rack,
        (header, left): (Rect, Rect),
        form: &mut Option<Form>,
        message: &mut Message,
    ) -> Option<Choice> {
        let color = ui.theme.heading;
        ui.label(COMMANDS, header, color);
        let mut right = left.right().min(header.right());
        let add = ui.from_right(&mut right, header.y, ADD);
        if ui.button(ADD, "", add, true, ButtonKind::Plain) {
            if form.as_ref().is_some_and(Form::is_changed) {
                message.error(UNSAVED);
            } else {
                *form = Some(Form::add());
                message.clear();
            }
        }
        let shown = if is_low(ui, left) {
            LOW_COMMAND_ROWS
        } else {
            COMMAND_ROWS
        };
        let b = ui.border;
        let height = shown * (ui.button_height() + 2 * b) + 2 * b;
        let area = Rect {
            height: height as f32,
            ..left
        };
        let position = |command| {
            let mut commands = rack.commands.iter();
            commands.position(|row| row.command.id == command)
        };
        self.commands.selected = match self.selected {
            Some(Choice::Command(command)) => position(command),
            _ => None,
        };
        let is_free = form.is_none() && !self.viewer.focused;
        let keys = is_free && self.commands.selected.is_some();
        let list = ui.list(area, rack.commands.len(), true, keys, &mut self.commands);
        if let Some(selected) = self.commands.selected {
            self.selected = Some(Choice::Command(rack.commands[selected].command.id));
        }
        let mut clicked = None;
        let size = ui.button_height() as f32;
        for index in list.first..list.end.min(rack.commands.len()) {
            let command = &rack.commands[index];
            let (id, name) = (command.command.id, command.command.name.as_str());
            let mut row = list.row(index);
            let button = Rect::new(row.right() - size - b as f32, row.y + b as f32, size, size);
            row.width = button.x - scaled(ui, GAP) - row.x;
            let is_selected = form.is_none() && self.selected == Some(Choice::Command(id));
            ui.list_row(row, is_selected);
            draw_command(ui, command, Run::of(command, rack), row, is_selected);
            let starts = command.active.is_empty();
            let label = if starts { START } else { STOP_COMMAND };
            if ui.run_button(label, name, button, starts) {
                message.clear();
                if starts {
                    let waits = place.floor.start_command(id);
                    self.acts.push(Act::Start(Some(waits)));
                    clicked = Some(Choice::Command(id));
                } else {
                    for job in &command.active {
                        let key = JobKey {
                            agent: None,
                            id: *job,
                        };
                        if let Err(problem) = place.floor.rack_stop(key) {
                            message.error(problem);
                        }
                    }
                }
            }
            if ui.is_clicked(COMMAND, name, row) {
                self.is_open = true;
                clicked = Some(Choice::Command(id));
            }
        }
        clicked
    }

    /// The jobs with their heading. Returns the job of a click.
    fn draw_jobs(
        &mut self,
        ui: &mut Ui,
        place: &Place,
        rows: &[Row],
        area: Rect,
        message: &mut Message,
    ) -> Option<Choice> {
        let active = rows.iter().filter(|row| row.job.state.is_active()).count();
        let finished = rows.len() - active;
        let color = ui.theme.heading;
        let title = format!("Background jobs: {active} active, {finished} finished");
        let height = ui.button_height() as f32;
        ui.label(&title, Rect { height, ..area }, color);
        let left = Rect {
            y: area.y + height,
            height: area.height - height,
            ..area
        };
        let cell = ui.cell as f32;
        let selected = self.selected().and_then(|(agent, job)| {
            let mut rows = rows.iter();
            rows.position(|row| row.agent.id == agent && row.job.id == job)
        });
        self.list.selected = selected;
        if std::mem::take(&mut self.reveals)
            && let Some(selected) = selected
        {
            self.list.scroll = selected as i32;
        }
        let keys = !self.viewer.focused && selected.is_some();
        let list = ui.list(left, rows.len(), true, keys, &mut self.list);
        if rows.is_empty() {
            let mut row = list.row(0);
            row.x += cell;
            let color = ui.theme.muted;
            ui.label(EMPTY, row, color);
            return None;
        }
        if let Some(selected) = self.list.selected {
            let row = rows[selected];
            self.selected = Some(Choice::Job(row.agent.id, row.job.id));
        }
        let mut clicked = None;
        let mut acts_on = None;
        for (i, entry) in rows.iter().enumerate().take(list.end).skip(list.first) {
            let mut row = list.row(i);
            // Both buttons have the same width.
            let button = ui.cut_button(&mut row, DELETE);
            let command = entry.job.command_line();
            let is_selected = Some(i) == self.list.selected;
            ui.list_row(row, is_selected);
            draw_row(ui, entry, &command, row, is_selected);
            let state = entry.job.state;
            let label = if state.is_active() { STOP } else { DELETE };
            // A job that already stops has no button.
            let has_button =
                !state.is_active() || matches!(state, JobState::Queued | JobState::Running);
            if has_button && ui.button(label, &command, button, true, ButtonKind::Danger) {
                acts_on = Some(*entry);
            }
            if ui.is_clicked(JOB, &command, row) {
                self.is_open = true;
                clicked = Some(Choice::Job(entry.agent.id, entry.job.id));
            }
        }
        if let Some(Row { agent, job, .. }) = acts_on {
            let (agent, is_active, job) = (agent.id, job.state.is_active(), job.id);
            let command = if is_active {
                Command::StopJob { agent, job }
            } else {
                Command::RemoveJob { agent, job }
            };
            message.execute(place, command);
        }
        clicked
    }

    /// The details of the selected row. In a narrow window, `header` has the title and the button.
    fn draw_right(
        &mut self,
        ui: &mut Ui,
        place: &Place,
        (rack, rows): (&Rack, &[Row]),
        (header, area): (Option<Rect>, Rect),
        form: &mut Option<Form>,
    ) {
        match self.selected {
            Some(Choice::Job(agent, job)) => {
                let mut rows = rows.iter();
                if let Some(row) = rows.find(|row| row.agent.id == agent && row.job.id == job) {
                    self.draw_details(ui, place, row, (header, area));
                }
            }
            Some(Choice::Command(id)) => {
                let mut commands = rack.commands.iter();
                if let Some(command) = commands.find(|row| row.command.id == id) {
                    self.draw_command_details(ui, place, (rack, command), (header, area), form);
                }
            }
            None => {}
        }
    }

    fn set_output(&mut self, job: JobId, output: &JobOutput) {
        self.revision = Some((job, output.revision));
        self.output.clear();
        if output.truncated {
            self.output.push_str(CUT_START);
        }
        self.output.push_str(&output.text);
    }

    /// The revision that the window has of a job.
    fn known(&self, job: JobId) -> Option<u64> {
        let (known, revision) = self.revision?;
        (known == job).then_some(revision)
    }

    fn read_output(&mut self, place: &Place, row: &Row) {
        let (agent, job) = (row.agent.id, row.job.id);
        if let Some(output) = place.floor.job_output(agent, job, self.known(job)) {
            self.set_output(job, &output);
        }
    }

    fn read_command_output(&mut self, place: &Place, run: Option<Run>) {
        let Some(run) = run else {
            self.revision = None;
            self.output.clear();
            return;
        };
        let job = run.job.id;
        let known = self.known(job);
        if known.is_none() {
            // The output of the job before.
            self.output.clear();
            self.follow = true;
        }
        match run.output {
            Some(output) if known != Some(output.revision) || self.output.is_empty() => {
                self.set_output(job, output);
                if let Some(error) = &run.job.error {
                    if !self.output.is_empty() && !self.output.ends_with('\n') {
                        self.output.push('\n');
                    }
                    self.output.push_str(error);
                }
            }
            Some(_) => {}
            None => {
                let key = JobKey {
                    agent: None,
                    id: job,
                };
                if let Some(output) = place.floor.rack_output(key, known) {
                    self.set_output(job, &output);
                }
            }
        }
    }

    fn draw_command_details(
        &mut self,
        ui: &mut Ui,
        place: &Place,
        (rack, row): (&Rack, &CommandRow),
        (header, area): (Option<Rect>, Rect),
        form: &mut Option<Form>,
    ) {
        let command = &row.command;
        let run = Run::of(row, rack);
        let line = ui.line as f32;
        let width = area.width as i32;
        let theme = &ui.theme;
        let (heading, muted, text) = (theme.heading, theme.muted, theme.text);
        let button = ui.button_height() as f32;
        let bottom = area.bottom() - button;
        let (mut right, top) = header.map_or((area.right(), bottom), |row| (row.right(), row.y));
        let edit = ui.from_right(&mut right, top, EDIT);
        let (first, y) = title_place(ui, header, area, right);
        ui.label(&command.name, first, heading);
        // A long description cannot hide the output.
        let limit = Some(match header {
            Some(_) => narrow_rows(ui, area),
            None => ((area.height / 4.0) as i32 / ui.line).max(1) as usize,
        });
        let at = (area.x as i32, y as i32);
        ui.paragraph(&command.description, at, width, limit, text);
        let gap = (2 * ui.border) as f32;
        let mut y = y + ui.text_height(&command.description, width, limit) as f32 + gap;

        let mut load = load_label(command.load).to_owned();
        if command.gpu {
            load.push_str(", GPU");
        }
        let priority: TodoPriority = command.priority;
        let timeout = timeout_label(command.timeout());
        let status = run.map(|run| (run.label(), run.color(ui)));
        let time = run.map(|run| job_duration(run.job, &ui.clock));
        let time = time
            .filter(|time| !time.is_empty())
            .map(|time| (time, text));
        let load = ("Load", Some((load, text)));
        let priority = ("Priority", Some((priority.label().to_owned(), text)));
        let timeout = ("Timeout", Some((timeout, text)));
        let (status, time) = (("Status", status), ("Time", time));
        // The parts of the width for each value.
        let (rows, parts) = if header.is_some() {
            let first = vec![(load, 1.0), (priority, 1.0), (timeout, 1.0)];
            (vec![first, vec![(status, 2.0), (time, 1.0)]], 3.0)
        } else {
            let first = vec![(load, 1.0), (status, 1.0)];
            let second = vec![(priority, 1.0), (time, 1.0)];
            (vec![first, second, vec![(timeout, 1.0)]], 2.0)
        };
        let part = (area.width / parts).trunc();
        for row in rows {
            let mut x = area.x;
            for ((name, value), parts) in row {
                let place = Rect::new(x, y, part * parts, line);
                x = place.right();
                let Some((value, color)) = value else {
                    continue;
                };
                ui.label(name, place, muted);
                let columns = if header.is_some() {
                    columns(name) + 1
                } else {
                    NAME_COLUMNS
                };
                let start = (columns * ui.cell) as f32;
                let place = Rect {
                    x: place.x + start,
                    width: place.width - start,
                    ..place
                };
                ui.label(&value, place, color);
            }
            y += line;
        }
        y += gap;
        let place_of_line = Rect::new(area.x, y, area.width, button);
        ui.sunken(place_of_line, false);
        let pad = (ui.border + FIELD_PAD) as f32;
        let inner = Rect {
            x: area.x + pad,
            width: area.width - 2.0 * pad,
            ..place_of_line
        };
        ui.label("$", inner, muted);
        let indent = (2 * ui.cell) as f32;
        let inner = Rect {
            x: inner.x + indent,
            width: inner.width - indent,
            ..inner
        };
        // The line of the next start. A job that runs keeps its own line after an edit.
        let active = run.filter(|run| run.job.state.is_active());
        let argv = active.map_or(&command.command, |run| &run.job.argv);
        ui.label(&command_line(argv), inner, text);
        y += button + GAP as f32;

        self.read_command_output(place, run);
        if ui.button(EDIT, "", edit, true, ButtonKind::Plain) {
            *form = Some(Form::edit(command));
        }
        let bottom = if header.is_some() {
            area.bottom()
        } else {
            bottom - GAP as f32
        };
        let output = Rect::new(area.x, y, area.width, bottom - y);
        let follow = Some(&mut self.follow);
        ui.viewer(OUTPUT, &mut self.viewer, &self.output, output, follow);
    }

    fn draw_details(
        &mut self,
        ui: &mut Ui,
        place: &Place,
        row: &Row,
        (header, area): (Option<Rect>, Rect),
    ) {
        let (job, line) = (row.job, ui.line as f32);
        let mut title = format!(
            "{}, job #{} {}",
            row.agent.name,
            job.id,
            progress(row, &ui.clock)
        );
        if let Some(code) = job.exit_code {
            title.push_str(&format!(", exit code {code}"));
        }
        let theme = &ui.theme;
        let (heading, muted, text, danger) =
            (theme.heading, theme.muted, theme.text, theme.danger_text);
        let right = header.map_or(area.right(), |row| row.right());
        let (first, mut y) = title_place(ui, header, area, right);
        ui.label(&title, first, heading);
        let times = times(row, &ui.clock);
        let row_at = |y: f32| Rect::new(area.x, y, area.width, line);
        ui.label(&times, row_at(y), muted);
        y += line;
        let width = area.width as i32;
        let description = row.entry.map(|entry| entry.description.as_str());
        if let Some(description) = description.filter(|text| !text.is_empty()) {
            let limit = Some(match header {
                Some(_) => narrow_rows(ui, area),
                None => DESCRIPTION_ROWS,
            });
            let at = (area.x as i32, y as i32);
            ui.paragraph(description, at, width, limit, heading);
            y += ui.text_height(description, width, limit) as f32;
        }
        let command = job.command_line();
        // A long command cannot hide the output.
        let at = (area.x as i32, y as i32);
        if header.is_some() {
            let limit = Some(narrow_rows(ui, area));
            ui.paragraph(&command, at, width, limit, text);
            y += ui.text_height(&command, width, limit) as f32;
        } else {
            let limit = (area.height / 3.0) as i32 / ui.line * ui.line;
            let height = ui.text_height(&command, width, None).min(limit);
            ui.canvas.begin_clip(Rect::at(at.0, at.1, width, height));
            ui.paragraph(&command, at, width, None, text);
            ui.canvas.end_clip();
            y += height as f32;
        }
        if let Some(error) = &job.error {
            ui.label(error, row_at(y), danger);
        }
        // The line of the error stays free, so that the output does not move. A narrow window has no
        // space for that.
        if header.is_none() || job.error.is_some() {
            y += line;
        }
        y += GAP as f32;
        self.read_output(place, row);
        let place = Rect::new(area.x, y, area.width, area.bottom() - y);
        let follow = Some(&mut self.follow);
        ui.viewer(OUTPUT, &mut self.viewer, &self.output, place, follow);
    }
}

/// The place of the title of the details, and the start of the rest. A narrow window has it in the header.
fn title_place(ui: &Ui, header: Option<Rect>, area: Rect, right: f32) -> (Rect, f32) {
    match header {
        Some(row) => (Rect::new(row.x, row.y, right - row.x, row.height), area.y),
        None => {
            let height = ui.line as f32;
            (Rect { height, ..area }, area.y + height)
        }
    }
}

/// The rows of the description and of the command in a narrow window.
fn narrow_rows(ui: &Ui, area: Rect) -> usize {
    (area.height as i32 / NARROW_PART / ui.line).max(1) as usize
}

/// The part of the window for a question.
pub fn page_area(ui: &Ui, header: Rect, body: Rect) -> Rect {
    let b = ui.border as f32;
    let top = header.y - b;
    let bottom = body.bottom() + (GAP + ui.line) as f32 + b;
    Rect::new(body.x - b, top, body.width + 2.0 * b, bottom - top)
}

fn draw_command(ui: &mut Ui, command: &CommandRow, run: Option<Run>, row: Rect, is_selected: bool) {
    let cell = ui.cell as f32;
    let x = row.x + 2.0 * cell;
    let mut name = Rect {
        x,
        width: row.right() - x - cell,
        ..row
    };
    if let Some(run) = run {
        draw_dot(ui, run.job, row);
        if run.job.state != JobState::Running {
            let label = run.label();
            // The name keeps the half of the row.
            let width = ((columns(&label) * ui.cell) as f32).min((name.width / 2.0).trunc());
            let color = run.color(ui);
            let area = Rect {
                x: name.right() - width,
                width,
                ..row
            };
            ui.label(&label, area, color);
            name.width -= width + cell;
        }
    }
    let theme = &ui.theme;
    let color = if is_selected {
        theme.accent_text
    } else {
        theme.text
    };
    ui.label(&command.command.name, name, color);
}

fn draw_row(ui: &mut Ui, entry: &Row, command: &str, row: Rect, is_selected: bool) {
    let cell = ui.cell as f32;
    let job = entry.job;
    let theme = &ui.theme;
    let (color, second) = if is_selected {
        (theme.accent_text, theme.accent_text)
    } else {
        (theme.text, theme.muted)
    };
    draw_dot(ui, job, row);
    let at = Rect {
        x: row.right() - (TIME_COLUMNS + 1) as f32 * cell,
        width: TIME_COLUMNS as f32 * cell,
        ..row
    };
    let owner = Rect {
        x: row.x + 2.0 * cell,
        width: OWNER_COLUMNS as f32 * cell,
        ..row
    };
    let x = owner.right() + cell;
    let text = Rect {
        x,
        width: at.x - x - cell,
        ..row
    };
    ui.label(&entry.agent.name, owner, second);
    let progress = progress(entry, &ui.clock);
    ui.label(&format!("{progress}  {command}"), text, color);
    let start = entry.since().unwrap_or(0);
    let start = ui.clock.text(start, TimeFormat::Short);
    ui.label(&start, at, second);
}
