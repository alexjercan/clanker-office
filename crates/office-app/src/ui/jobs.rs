//! The server rack: the background jobs of all agents, and the output of one of them.

use office_core::agent::AgentSummary;
use office_core::api::Command;
use office_core::ids::{AgentId, JobId};
use office_core::job::{JobState, JobView};

use super::canvas::Rect;
use super::clock::{Clock, TimeFormat};
use super::computer::Place;
use super::controls::{ButtonKind, ListState};
use super::editor::Editor;
use super::files::{LIST_PERCENT, OWNER_COLUMNS, TIME_COLUMNS};
use super::prop::{Frame, agents_by_desk};
use super::tooltip::{job_duration, job_state};
use super::{GAP, Ui};

const DOT: i32 = 6;
const STOP: &str = "Stop";
const DELETE: &str = "\u{d7} Delete";
const EMPTY: &str = "No agent has a background job.";
const CUT_START: &str = "(The start of the output is not available.)\n";
const NOT_STARTED: &str = "Not started";
const OUTPUT: &str = "Output";
const JOB: &str = "Job";

#[derive(Clone, Copy)]
struct Row<'a> {
    agent: &'a AgentSummary,
    job: &'a JobView,
}

/// Active jobs first, and the last start first in both groups. Jobs that did not start are last.
fn rows<'a>(place: &Place<'a>) -> Vec<Row<'a>> {
    let mut rows: Vec<Row> = Vec::new();
    for agent in agents_by_desk(place) {
        if let Some(view) = place.view.agent(agent.id) {
            rows.extend(view.jobs.iter().map(|job| Row { agent, job }));
        }
    }
    rows.sort_by_key(|Row { agent, job }| {
        let is_active = job.state.is_active();
        // In the same second: by desk, and the newest job of an agent first.
        let newest = |at: i64| std::cmp::Reverse(at);
        (
            !is_active,
            newest(job.started_at.unwrap_or(0)),
            agent.desk,
            std::cmp::Reverse(job.id),
        )
    });
    rows
}

/// The state and the duration. A job that did not start has only a state.
fn progress(job: &JobView, clock: &Clock) -> String {
    let duration = job_duration(job, clock);
    let state = job_state(job);
    if duration.is_empty() {
        state.to_owned()
    } else {
        format!("{state} {duration}")
    }
}

/// The start, and the end of a finished job.
fn times(job: &JobView, clock: &Clock) -> String {
    let text = |at: Option<i64>| clock.text(at.unwrap_or(0), TimeFormat::Full);
    let start = text(job.started_at);
    if start.is_empty() {
        NOT_STARTED.to_owned()
    } else if job.state.is_active() {
        format!("Started {start}")
    } else {
        format!("Started {start}, ended {}", text(job.ended_at))
    }
}

/// The state of the open rack.
#[derive(Clone, Debug)]
pub struct Jobs {
    /// `None` is the first job of the list.
    selected: Option<(AgentId, JobId)>,
    list: ListState,
    viewer: Editor,
    follow: bool,
    /// Scroll the list to the selected job.
    reveals: bool,
    output: String,
    revision: Option<u64>,
}

impl Default for Jobs {
    fn default() -> Self {
        Self {
            selected: None,
            list: ListState::default(),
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
            selected: Some((agent, job)),
            reveals: true,
            ..Self::default()
        }
    }

    pub fn selected(&self) -> Option<(AgentId, JobId)> {
        self.selected
    }

    pub fn update(&mut self, ui: &mut Ui, frame: Frame) {
        let Frame {
            place,
            header,
            body,
            message,
            ..
        } = frame;
        let rows = rows(place);
        let active = rows.iter().filter(|row| row.job.state.is_active()).count();
        let finished = rows.len() - active;
        let color = ui.theme.heading;
        let title = format!("Background jobs: {active} active, {finished} finished");
        ui.label(&title, header, color);
        let cell = ui.cell as f32;
        let left = Rect {
            width: (body.width * LIST_PERCENT / 100.0).trunc(),
            ..body
        };
        let position = |(agent, job)| {
            let mut rows = rows.iter();
            rows.position(|row| row.agent.id == agent && row.job.id == job)
        };
        let selected = self.selected.and_then(position);
        self.list.selected = selected.or((!rows.is_empty()).then_some(0));
        if std::mem::take(&mut self.reveals)
            && let Some(selected) = selected
        {
            self.list.scroll = selected as i32;
        }
        let keys = !self.viewer.focused;
        let list = ui.list(left, rows.len(), true, keys, &mut self.list);
        if rows.is_empty() {
            let mut row = list.row(0);
            row.x += cell;
            let color = ui.theme.muted;
            ui.label(EMPTY, row, color);
            return;
        }
        let mut selected = self.list.selected.unwrap_or(0);
        let mut acts_on = None;
        for (i, entry) in rows.iter().enumerate().take(list.end).skip(list.first) {
            let mut row = list.row(i);
            // Both buttons have the same width.
            let button = ui.cut_button(&mut row, DELETE);
            let command = entry.job.command_line();
            let is_selected = i == selected;
            ui.list_row(row, is_selected);
            draw_row(ui, entry, &command, row, is_selected);
            let state = entry.job.state;
            let label = if state.is_active() { STOP } else { DELETE };
            // A job that already stops has no button.
            let has_button = !state.is_active() || state == JobState::Running;
            if has_button && ui.button(label, &command, button, true, ButtonKind::Danger) {
                acts_on = Some(*entry);
            }
            if ui.is_clicked(JOB, &command, row) {
                selected = i;
            }
        }
        let row = rows[selected];
        let id = (row.agent.id, row.job.id);
        if self.selected != Some(id) {
            *self = Self {
                selected: Some(id),
                list: self.list,
                ..Self::default()
            };
        }
        let x = left.right() + (2 * GAP) as f32;
        let area = Rect::new(x, body.y, body.right() - x, body.height);
        self.draw_details(ui, place, &row, area);
        if let Some(Row { agent, job }) = acts_on {
            let (agent, is_active, job) = (agent.id, job.state.is_active(), job.id);
            let command = if is_active {
                Command::StopJob { agent, job }
            } else {
                Command::RemoveJob { agent, job }
            };
            message.execute(place, command);
        }
    }

    fn read_output(&mut self, place: &Place, row: &Row) {
        let output = place
            .floor
            .job_output(row.agent.id, row.job.id, self.revision);
        if let Some(output) = output {
            self.revision = Some(output.revision);
            self.output.clear();
            if output.truncated {
                self.output.push_str(CUT_START);
            }
            self.output.push_str(&output.text);
        }
    }

    fn draw_details(&mut self, ui: &mut Ui, place: &Place, row: &Row, area: Rect) {
        let (job, line) = (row.job, ui.line as f32);
        let mut title = format!(
            "{}, job #{} {}",
            row.agent.name,
            job.id,
            progress(job, &ui.clock)
        );
        if let Some(code) = job.exit_code {
            title.push_str(&format!(", exit code {code}"));
        }
        let theme = &ui.theme;
        let (heading, muted, text, danger) =
            (theme.heading, theme.muted, theme.text, theme.danger_text);
        let first = Rect {
            height: line,
            ..area
        };
        ui.label(&title, first, heading);
        let times = times(job, &ui.clock);
        let second = Rect {
            y: area.y + line,
            ..first
        };
        ui.label(&times, second, muted);
        let mut y = area.y + 2.0 * line;
        let command = job.command_line();
        let width = area.width as i32;
        // A long command cannot hide the output.
        let limit = (area.height / 3.0) as i32 / ui.line * ui.line;
        let height = ui.text_height(&command, width, None).min(limit);
        let at = (area.x as i32, y as i32);
        ui.canvas.begin_clip(Rect::at(at.0, at.1, width, height));
        ui.paragraph(&command, at, width, None, text);
        ui.canvas.end_clip();
        y += height as f32;
        if let Some(error) = &job.error {
            ui.label(error, Rect { y, ..first }, danger);
        }
        // The line of the error stays free, so that the output does not move.
        y += line + GAP as f32;
        self.read_output(place, row);
        let place = Rect::new(area.x, y, area.width, area.bottom() - y);
        let follow = Some(&mut self.follow);
        ui.viewer(OUTPUT, &mut self.viewer, &self.output, place, follow);
    }
}

fn draw_row(ui: &mut Ui, entry: &Row, command: &str, row: Rect, is_selected: bool) {
    let cell = ui.cell as f32;
    let job = entry.job;
    let is_good = job.state == JobState::Exited && job.exit_code == Some(0);
    let theme = &ui.theme;
    let dot = if job.state.is_active() {
        theme.heading
    } else if is_good {
        theme.led
    } else {
        theme.danger_border
    };
    let (color, second) = if is_selected {
        (theme.accent_text, theme.accent_text)
    } else {
        (theme.text, theme.muted)
    };
    let x = row.x as i32 + ui.cell / 2;
    let y = (row.y + (row.height - DOT as f32) / 2.0) as i32;
    ui.fill(Rect::at(x, y, DOT, DOT), dot);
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
    let progress = progress(job, &ui.clock);
    ui.label(&format!("{progress}  {command}"), text, color);
    let start = job.started_at.unwrap_or(0);
    let start = ui.clock.text(start, TimeFormat::Short);
    ui.label(&start, at, second);
}
