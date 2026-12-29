//! The commits of the project, and its page on GitHub. Only the user sends and gets commits here.

use std::sync::mpsc::Receiver;

use office_core::job::duration_text;
use office_core::repository::{
    CheckRun, CheckState, Commit, CommitRef, GitHub, GitHubOverview, Head, History, PullRequest,
    PushPlan, RefKind, Release,
};
use office_core::work::{FileChange, path_text};

use super::canvas::{Color, Rect};
use super::clock::TimeFormat;
use super::command::{is_low, is_narrow, scaled};
use super::computer::Place;
use super::controls::{ButtonKind, LIST_BAR_SPACE, ListState, Pill, Scroll};
use super::graph::{Graph, Line};
use super::jobs::page_area;
use super::load::{Load, poll};
use super::prop::{Frame, Message};
use super::question::{Decision, Question};
use super::utilization::{draw_separator, label_right};
use super::{GAP, PAD, Ui, columns};

const COMMITS: &str = "Commits";
const GITHUB: &str = "GitHub";
const SYNC: &str = "Sync";
const PUSH: &str = "Push";
const REFRESH: &str = "Refresh";
const BACK: &str = "< Commits";
const COMMIT: &str = "Commit";
const HASH: &str = "Copy commit ID";
const TITLE: &str = "Copy title";
const NO_BRANCH: &str = "HEAD is not on a branch";
const NO_REPOSITORY: &str = "The project folder is not in a Git repository.";
const NOT_CONNECTED: &str = "GitHub is not connected";
const PULL_REQUESTS: &str = "Pull requests";
const CHECKS: &str = "CI";
const RELEASES: &str = "Releases";

/// Ask for the commits again so many seconds after the last answer.
const COMMITS_REFRESH: f64 = 2.0;
/// The list reads so many older commits when it comes to its end.
const COMMITS_PART: usize = 200;
/// The characters of a commit ID for the user.
const ID_COLUMNS: usize = 7;
const REF_COLUMNS: usize = 20;
const LIST_ROWS: i32 = 9;
/// With less columns, only the details have the author and the commit ID.
const WIDE_COLUMNS: i32 = 92;
/// With less columns, the name of a release starts directly after its tag.
const NAME_COLUMNS: i32 = 16;
/// The least columns for the branch of a check.
const BRANCH_COLUMNS: i32 = 6;
/// Lengths of the design at the smallest size of the text.
const LANE: i32 = 14;
const GRAPH_WIDTH: i32 = 64;
const NODE: i32 = 8;
/// A line changes its lane in this part of a row, and it is straight in the rest.
const STRAIGHT: i32 = 6;
const AUTHOR_LEFT: i32 = 196;
const ID_LEFT: i32 = 114;
const TIME_LEFT: i32 = 46;
/// The lanes cannot hide the titles.
const LANES_PERCENT: f32 = 40.0;
const DOT: i32 = 9;

fn short(id: &str) -> &str {
    let end = id.char_indices().nth(ID_COLUMNS);
    end.map_or(id, |(end, _)| &id[..end])
}

fn cut(text: &str, most: usize) -> String {
    if text.chars().count() <= most {
        return text.to_owned();
    }
    text.chars().take(most - 3).chain("...".chars()).collect()
}

/// The end of a path is more useful than its start.
fn cut_start(path: &str, most: i32) -> String {
    let count = columns(path);
    if count <= most {
        return path.to_owned();
    }
    let kept = (most - 3).max(0);
    let rest = path.chars().skip((count - kept) as usize);
    "...".chars().chain(rest).collect()
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Tab {
    #[default]
    Commits,
    GitHub,
}

/// The state of the open window.
#[derive(Debug, Default)]
pub struct Git {
    tab: Tab,
    /// `None` without a repository.
    history: Load<Option<History>>,
    /// The parts of the history that the user reached after the first one.
    parts: usize,
    graph: Graph,
    /// The full ID.
    selected: Option<String>,
    list: ListState,
    /// The end of the visible commits.
    reached: usize,
    /// The files of this commit.
    files_of: Option<String>,
    files: Load<Vec<FileChange>>,
    details: Scroll,
    /// In a low window, one commit has the complete page.
    is_open: bool,
    /// The office reads what a push would do.
    planning: Option<Receiver<Result<PushPlan, String>>>,
    /// The question before a push.
    plan: Option<PushPlan>,
    /// A push or a sync that did not end.
    sending: Option<Receiver<Result<(), String>>>,
    github: Load<GitHub>,
    pull_requests: ListState,
    checks: ListState,
    releases: ListState,
}

fn lane_color(ui: &Ui, lane: usize) -> Color {
    let theme = &ui.theme;
    let colors = [
        theme.run_border,
        theme.ok_border,
        theme.diff_hunk,
        theme.danger_border,
    ];
    colors[lane % colors.len()]
}

/// The commits with their places in the list.
struct Sheet {
    rows: Rect,
    first: usize,
    height: i32,
}

impl Sheet {
    fn x(&self, ui: &Ui, lane: usize) -> i32 {
        self.rows.x as i32 + scaled(ui, LANE * (lane as i32 + 1)) as i32
    }

    /// The middle of a row. It can be outside of the list.
    fn y(&self, row: usize) -> i32 {
        let rows = row as i32 - self.first as i32;
        self.rows.y as i32 + rows * self.height + self.height / 2
    }

    fn vertical(&self, ui: &mut Ui, x: i32, top: i32, bottom: i32, color: Color) {
        // A long history does not need the hidden part.
        let top = top.max(self.rows.y as i32);
        let bottom = bottom.min(self.rows.bottom() as i32);
        if bottom > top {
            let b = ui.border;
            ui.fill(Rect::at(x - b / 2, top, b, bottom - top), color);
        }
    }

    fn slope(&self, ui: &mut Ui, (x, y): (i32, i32), (end_x, end_y): (i32, i32), color: Color) {
        if end_y < self.rows.y as i32 || y > self.rows.bottom() as i32 {
            return;
        }
        let step = (ui.border / 2).max(1);
        let steps = ((end_y - y) / step).max(1);
        for index in 0..=steps {
            let x = x + (end_x - x) * index / steps;
            let area = Rect::at(x - ui.border / 2, y + index * step, ui.border, step);
            ui.fill(area, color);
        }
    }

    fn line(&self, ui: &mut Ui, line: &Line) {
        let color = lane_color(ui, line.lane);
        let bend = self.height - scaled(ui, STRAIGHT) as i32;
        let (mut top, mut bottom) = (self.y(line.from), self.y(line.to));
        let [start, lane, end] = [line.start, line.lane, line.end].map(|lane| self.x(ui, lane));
        if start != lane {
            self.slope(ui, (start, top), (lane, top + bend), color);
            top += bend;
        }
        if end != lane {
            self.slope(ui, (lane, bottom - bend), (end, bottom), color);
            bottom -= bend;
        }
        self.vertical(ui, lane, top, bottom, color);
    }

    fn node(&self, ui: &mut Ui, row: usize, lane: usize, hollow: bool) {
        let size = scaled(ui, NODE) as i32 + ui.border;
        let area = Rect::at(
            self.x(ui, lane) - size / 2,
            self.y(row) - size / 2,
            size,
            size,
        );
        let color = lane_color(ui, lane);
        ui.fill(area, color);
        if hollow {
            let fill = ui.theme.input;
            ui.fill(area.shrink(ui.border as f32), fill);
        }
    }
}

fn ref_look(ui: &Ui, kind: RefKind) -> Pill {
    let theme = &ui.theme;
    let (border, fill, text) = match kind {
        RefKind::Head => (theme.primary_border, theme.primary, theme.primary_text),
        RefKind::Branch => (theme.run_text, theme.run, theme.run_text),
        RefKind::Remote => (theme.memo_in_text, theme.memo_in, theme.memo_in_text),
        RefKind::Tag => (theme.muted, theme.tool, theme.muted),
    };
    Pill { border, fill, text }
}

/// Draw a small box. Returns its right end.
fn draw_pill(ui: &mut Ui, label: &str, x: f32, row: Rect, look: Pill) -> f32 {
    let b = ui.border as f32;
    let pad = 2.0 * b;
    let width = (columns(label) * ui.cell) as f32 + 2.0 * pad;
    let height = ui.line as f32 - 2.0 * b;
    let y = row.y + ((row.height - height) / 2.0).trunc();
    let area = Rect::new(x, y, width, height);
    ui.fill(area, look.border);
    ui.fill(area.shrink((ui.border / 2).max(1) as f32), look.fill);
    let text = Rect::new(x + pad, y, width - 2.0 * pad, height);
    ui.label(label, text, look.text);
    area.right()
}

/// The state of a check at the start of a row.
/// `None`: nothing checks it.
fn draw_check(ui: &mut Ui, state: Option<CheckState>, x: f32, row: Rect) {
    let size = scaled(ui, DOT);
    let y = row.y + ((row.height - size) / 2.0).trunc();
    let area = Rect::new(x, y, size, size);
    let theme = &ui.theme;
    let (color, hole) = (
        match state {
            Some(CheckState::Running) => theme.run_border,
            Some(CheckState::Passed) => theme.ok_border,
            Some(CheckState::Failed) => theme.danger_border,
            Some(CheckState::Neutral) | None => theme.muted,
        },
        theme.input,
    );
    ui.fill(area, color);
    if !matches!(state, Some(CheckState::Passed | CheckState::Failed)) {
        ui.fill(area.shrink(ui.border as f32), hole);
    }
}

/// Why the branch cannot go to a remote.
fn push_problem(history: &History) -> Option<String> {
    match (&history.head, &history.upstream) {
        (Head::Detached(_), _) => Some(NO_BRANCH.to_owned()),
        (Head::Branch { name, commit }, None) => commit
            .is_some()
            .then(|| format!("{name} has no upstream branch")),
        (_, Some(upstream)) if upstream.commit.is_none() => {
            Some(format!("{} is not on this computer", upstream.at))
        }
        _ => None,
    }
}

impl Git {
    /// Escape goes back one step in the window. Returns false if the window must close.
    pub fn keep(&mut self) -> bool {
        // The question reads the key itself.
        self.plan.is_some() || std::mem::take(&mut self.is_open)
    }

    fn limit(&self) -> usize {
        (self.parts + 1) * COMMITS_PART
    }

    fn read_again(&mut self) {
        self.history.waits = None;
        self.history.at = f64::NEG_INFINITY;
    }

    fn poll(&mut self, place: &Place, elapsed: f64, message: &mut Message) {
        if let Some(result) = poll(&mut self.sending) {
            match result {
                Ok(()) => message.clear(),
                Err(problem) => message.error(problem),
            }
            // The branches can be at other commits now.
            self.read_again();
        }
        match poll(&mut self.planning) {
            Some(Ok(plan)) => self.plan = Some(plan),
            Some(Err(problem)) => message.error(problem),
            None => {}
        }
        if self.history.poll(elapsed)
            && let Some(Some(history)) = self.history.get()
        {
            self.graph = Graph::read(&history.commits);
        }
        let is_old = self.history.value.is_none()
            || elapsed - self.history.at >= COMMITS_REFRESH && self.sending.is_none();
        if self.history.waits.is_none() && is_old {
            self.history.request(place.floor.history(self.limit()));
        }
        self.github.poll(elapsed);
        let is_new = self.github.value.is_none() && self.github.waits.is_none();
        if self.tab == Tab::GitHub && is_new {
            self.github.request(place.floor.github());
        }
        self.files.poll(elapsed);
    }

    pub fn update(&mut self, ui: &mut Ui, frame: Frame) {
        let Frame {
            place,
            header,
            body,
            message,
            ..
        } = frame;
        self.poll(place, ui.clock.elapsed, message);
        // The drawing changes the other parts of the window.
        let loaded = std::mem::take(&mut self.history);
        let accept = ui.accept;
        // The click that opens the question does not answer it.
        let asks = self.plan.is_some();
        ui.accept = accept && !asks;
        let line = Rect::new(
            body.x,
            body.bottom() + GAP as f32,
            body.width,
            ui.line as f32,
        );
        let problem_color = ui.theme.err_text;
        match loaded.get() {
            Some(None) => {
                ui.sunken(body, false);
                let inner = body.shrink(PAD as f32);
                let muted = ui.theme.muted;
                let at = (inner.x as i32, inner.y as i32 - ui.border);
                ui.paragraph(NO_REPOSITORY, at, inner.width as i32, None, muted);
            }
            Some(Some(history)) => {
                self.draw_header(ui, place, header, Some(history), message);
                match self.tab {
                    Tab::Commits => {
                        if let Some(problem) = push_problem(history)
                            && message.text().is_empty()
                        {
                            ui.label(&problem, line, problem_color);
                        }
                        self.draw_commits(ui, place, history, body);
                    }
                    Tab::GitHub => self.draw_github(ui, body, message),
                }
            }
            None => {
                self.draw_header(ui, place, header, None, message);
                match (self.tab, loaded.problem()) {
                    (Tab::GitHub, _) => self.draw_github(ui, body, message),
                    (Tab::Commits, problem) => {
                        ui.sunken(body, false);
                        if let Some(problem) = problem
                            && message.text().is_empty()
                        {
                            ui.label(problem, line, problem_color);
                        }
                    }
                }
            }
        }
        self.history = loaded;
        // The end of the list is visible, and there are older commits.
        if let Some(Some(history)) = self.history.get()
            && history.more
            && self.reached >= history.commits.len()
            && history.commits.len() >= self.limit()
        {
            self.parts += 1;
            self.read_again();
        }
        ui.accept = accept;
        if asks {
            self.ask_push(ui, place, page_area(ui, header, body));
        }
    }

    fn draw_header(
        &mut self,
        ui: &mut Ui,
        place: &Place,
        header: Rect,
        history: Option<&History>,
        message: &mut Message,
    ) {
        let mut x = header.x;
        for (tab, label) in [(Tab::Commits, COMMITS), (Tab::GitHub, GITHUB)] {
            let width = ui.button_width(label) as f32;
            let kind = if self.tab == tab {
                ButtonKind::Primary
            } else {
                ButtonKind::Plain
            };
            if ui.button(label, "", Rect { x, width, ..header }, true, kind) {
                self.tab = tab;
                self.is_open = false;
            }
            x += width + GAP as f32;
        }
        let mut right = header.right();
        if self.tab == Tab::GitHub {
            let area = ui.from_right(&mut right, header.y, REFRESH);
            let enabled = self.github.waits.is_none();
            if ui.button(REFRESH, "", area, enabled, ButtonKind::Plain) {
                self.github.request(place.floor.github());
            }
            return;
        }
        let is_free = self.sending.is_none() && self.planning.is_none();
        let upstream = history.and_then(|history| history.upstream.as_ref());
        let push = ui.from_right(&mut right, header.y, PUSH);
        let enabled = is_free && upstream.is_some_and(|upstream| upstream.ahead > 0);
        if ui.button(PUSH, "", push, enabled, ButtonKind::Primary) {
            self.planning = Some(place.floor.push_plan());
            message.clear();
        }
        let sync = ui.from_right(&mut right, header.y, SYNC);
        // The office does the sync only if the branches are still the ones that the user sees.
        let from = match history.map(|history| (&history.head, upstream)) {
            Some((Head::Branch { name, .. }, Some(upstream))) => Some((name, &upstream.at)),
            _ => None,
        };
        if ui.button(SYNC, "", sync, is_free && from.is_some(), ButtonKind::Plain)
            && let Some((branch, from)) = from
        {
            self.sending = Some(place.floor.sync(branch.clone(), from.clone()));
            message.clear();
        }
    }

    fn ask_push(&mut self, ui: &mut Ui, place: &Place, page: Rect) {
        let Some(plan) = &self.plan else {
            return;
        };
        let question = Question {
            text: &format!("Push {} to {}?", plan.branch, plan.to),
            values: &[(COMMIT, short(&plan.commit)), ("To", &plan.url)],
            yes: PUSH,
            kind: ButtonKind::Primary,
        };
        match ui.question(&question, page) {
            Some(Decision::Yes) => {
                self.sending = self.plan.take().map(|plan| place.floor.push(plan));
            }
            Some(Decision::No) => self.plan = None,
            None => {}
        }
    }

    fn draw_commits(&mut self, ui: &mut Ui, place: &Place, history: &History, body: Rect) {
        let commits = &history.commits;
        let low = is_low(ui, body);
        let position = |id: &str| commits.iter().position(|commit| commit.hash == id);
        let selected = self.selected.as_deref().and_then(position);
        if selected.is_none() {
            self.is_open = false;
        }
        self.list.selected = selected.or((!commits.is_empty()).then_some(0));
        let step = ui.border as f32 / 2.0;
        let row_height = ui.line + 3 * ui.border;
        if !(low && self.is_open) {
            let height = if low {
                body.height
            } else {
                (LIST_ROWS * row_height + 2 * ui.border) as f32
            };
            let area = Rect { height, ..body };
            let clicked = self.draw_list(ui, commits, area, row_height);
            let index = clicked.or(self.list.selected);
            if let Some(commit) = index.and_then(|index| commits.get(index)) {
                self.select(commit);
            }
            self.is_open = low && clicked.is_some();
            if low {
                return;
            }
        }
        let index = self.selected.as_deref().and_then(position);
        let Some(commit) = index.and_then(|index| commits.get(index)) else {
            return;
        };
        if self.files_of.as_ref() != Some(&commit.hash) {
            self.files_of = Some(commit.hash.clone());
            self.files = Load::default();
            self.files
                .request(place.floor.commit_files(commit.hash.clone()));
        }
        let mut top = body.y;
        if low {
            let mut row = Rect {
                height: ui.button_height() as f32,
                ..body
            };
            row.width = ui.button_width(BACK) as f32;
            if ui.button(BACK, "", row, true, ButtonKind::Plain) || ui.accept && ui.input.back() {
                self.is_open = false;
            }
            top = row.bottom() + GAP as f32;
        } else {
            top += (LIST_ROWS * row_height + 2 * ui.border) as f32 + 8.0 * step;
        }
        let area = Rect::new(body.x, top, body.width, body.bottom() - top);
        let stacked = low || is_narrow(ui, body, WIDE_COLUMNS);
        self.draw_commit(ui, commit, area, stacked);
    }

    fn select(&mut self, commit: &Commit) {
        if self.selected.as_ref() != Some(&commit.hash) {
            self.selected = Some(commit.hash.clone());
            self.details = Scroll::default();
        }
    }

    /// Returns the row of a click.
    fn draw_list(
        &mut self,
        ui: &mut Ui,
        commits: &[Commit],
        area: Rect,
        height: i32,
    ) -> Option<usize> {
        let list = ui.high_list(area, commits.len(), height, true, &mut self.list);
        let mut clicked = None;
        let end = list.end.min(commits.len());
        self.reached = end;
        let first = list.row(list.first);
        let graph_width = scaled(ui, GRAPH_WIDTH - 2 * LANE)
            .max(scaled(ui, LANE * (self.graph.width as i32 + 1)))
            .min(first.width * LANES_PERCENT / 100.0);
        // Three lanes have the space of the design.
        let start = graph_width.max(scaled(ui, GRAPH_WIDTH));
        let narrow = is_narrow(ui, area, WIDE_COLUMNS);
        for index in list.first..end {
            let commit = &commits[index];
            let row = list.row(index);
            let is_selected = self.list.selected == Some(index);
            if draw_commit_row(ui, commit, (row, start), narrow, is_selected) {
                clicked = Some(index);
            }
            draw_separator(ui, row, index + 1 == commits.len());
        }
        let sheet = Sheet {
            rows: Rect {
                height: (list.end - list.first) as f32 * height as f32,
                ..first
            },
            first: list.first,
            height,
        };
        ui.begin_clip(Rect {
            width: start - scaled(ui, 4),
            ..sheet.rows
        });
        for line in &self.graph.lines {
            if line.from < end && line.to >= list.first {
                sheet.line(ui, line);
            }
        }
        let lanes = self.graph.lanes.iter().zip(commits).enumerate();
        for (index, (lane, commit)) in lanes.take(end).skip(list.first) {
            sheet.node(ui, index, *lane, commit.unpushed);
        }
        ui.end_clip();
        clicked
    }

    fn draw_commit(&mut self, ui: &mut Ui, commit: &Commit, area: Rect, stacked: bool) {
        let step = ui.border as f32 / 2.0;
        let line = ui.line;
        ui.sunken(area, false);
        let inner = Rect::new(
            area.x + PAD as f32 + ui.border as f32,
            area.y + ui.border as f32,
            area.width - 2.0 * (PAD + ui.border) as f32,
            area.height - 2.0 * ui.border as f32,
        );
        let half = if stacked {
            inner.width - LIST_BAR_SPACE as f32
        } else {
            (area.width * 0.5).trunc() - 20.0 * step
        };
        let title_height = ui.text_height(&commit.title, half as i32, None);
        let files = self.files.get().map_or(&[][..], Vec::as_slice);
        let count = files.len() as i32;
        let info = title_height + 3 * line + (9.0 * step) as i32;
        let table = (5.0 * step) as i32 + count.max(1) * line;
        let content = if stacked {
            info + table
        } else {
            info.max(table)
        };
        let view = ui.pane(inner, content, &mut self.details);
        // The bar takes some space of the files.
        ui.begin_clip(view);
        let x = view.x;
        let mut y = view.y + 5.0 * step - self.details.offset as f32;
        let (heading, muted, text) = (ui.theme.heading, ui.theme.muted, ui.theme.text);
        let title = Rect::new(x, y, half, title_height as f32);
        ui.paragraph(
            &commit.title,
            (x as i32, y as i32),
            half as i32,
            None,
            heading,
        );
        if ui.is_clicked(TITLE, &commit.title, title) {
            ui.copied = Some(commit.title.clone());
        }
        underline(ui, title);
        y += title_height as f32 + 4.0 * step;
        let time = ui.clock.text(commit.at, TimeFormat::Letter);
        let name_width = (8 * ui.cell) as f32;
        for (name, value) in [
            (COMMIT, commit.hash.as_str()),
            ("Author", commit.author.as_str()),
            ("Date", &time),
        ] {
            ui.label(name, Rect::new(x, y, name_width, line as f32), muted);
            let width = half - name_width;
            let place = Rect::new(x + name_width, y, width, line as f32);
            if name == COMMIT {
                draw_id(ui, value, place, text);
            } else {
                ui.label(value, place, text);
            }
            y += line as f32;
        }
        let (left, mut y) = if stacked {
            (x, y + 5.0 * step)
        } else {
            let left = area.x + (area.width * 0.5).trunc();
            (left, view.y + 5.0 * step - self.details.offset as f32)
        };
        let width = view.right() - left;
        if let Some(problem) = self.files.problem() {
            let color = ui.theme.err_text;
            ui.paragraph(problem, (left as i32, y as i32), width as i32, None, color);
        }
        let first = ((view.y - y) as i32 / line).max(0);
        let shown = view.height as i32 / line + 2;
        y += (first * line) as f32;
        for file in files.iter().skip(first as usize).take(shown as usize) {
            let row = Rect::new(left, y, width, line as f32);
            draw_file(ui, file, row);
            y += line as f32;
        }
        ui.end_clip();
    }

    fn draw_github(&mut self, ui: &mut Ui, body: Rect, message: &Message) {
        let github = std::mem::take(&mut self.github);
        match github.get() {
            Some(GitHub::Disconnected(problem)) => {
                ui.empty_page(NOT_CONNECTED, problem.text(), body);
            }
            Some(GitHub::Connected(overview)) => self.draw_connected(ui, body, overview),
            None => {}
        }
        // With this error, the lists are old.
        let old = match github.get() {
            Some(GitHub::Connected(overview)) => overview.error.as_deref(),
            _ => None,
        };
        if let Some(problem) = github.problem().or(old)
            && message.text().is_empty()
        {
            let line = Rect::new(
                body.x,
                body.bottom() + GAP as f32,
                body.width,
                ui.line as f32,
            );
            let color = ui.theme.err_text;
            ui.label(problem, line, color);
        }
        self.github = github;
    }

    fn draw_connected(&mut self, ui: &mut Ui, body: Rect, overview: &GitHubOverview) {
        let (pulls, runs, releases) = (&overview.pulls, &overview.runs, &overview.releases);
        let step = ui.border as f32 / 2.0;
        let line = ui.line as f32;
        let gap = (2 * GAP) as f32;
        let title = 24.0 * step.max(line / 21.0);
        let width = ((body.width - gap) / 2.0).trunc();
        let right = body.x + width + gap;
        let heading = ui.theme.heading;
        let row_height = ui.line + 3 * ui.border;
        let part = |x: f32, y: f32, bottom: f32| {
            let area = Rect::new(x, y + title, width, bottom - y - title);
            (Rect::new(x, y, width, line), area)
        };

        let (head, area) = part(body.x, body.y, body.bottom());
        ui.label(PULL_REQUESTS, head, heading);
        let high = 2 * ui.line + 3 * ui.border;
        let list = ui.high_list(area, pulls.len(), high, false, &mut self.pull_requests);
        for index in list.first..list.end.min(pulls.len()) {
            let row = list.row(index);
            draw_pull_request(ui, &pulls[index], row);
            draw_separator(ui, row, index + 1 == pulls.len());
        }

        // The checks have a row more than the half.
        let middle = body.y + ((body.height + row_height as f32) / 2.0).trunc() + 5.0 * step;
        let (head, area) = part(right, body.y, middle);
        ui.label(CHECKS, head, heading);
        let list = ui.high_list(area, runs.len(), row_height, false, &mut self.checks);
        for index in list.first..list.end.min(runs.len()) {
            let row = list.row(index);
            draw_check_run(ui, &runs[index], row);
            draw_separator(ui, row, index + 1 == runs.len());
        }

        let (head, area) = part(right, middle + GAP as f32, body.bottom());
        ui.label(RELEASES, head, heading);
        let list = ui.high_list(area, releases.len(), row_height, false, &mut self.releases);
        for index in list.first..list.end.min(releases.len()) {
            let row = list.row(index);
            draw_release(ui, &releases[index], row);
            draw_separator(ui, row, index + 1 == releases.len());
        }
    }
}

/// A line under a text that takes a click, if the pointer is on it.
fn underline(ui: &mut Ui, area: Rect) {
    if ui.hovers(area) {
        let height = (ui.border / 2).max(1) as f32;
        let color = ui.theme.heading;
        let y = area.bottom() - height;
        ui.fill(Rect { y, height, ..area }, color);
    }
}

/// The short ID of a commit. A click copies the complete one. Returns true for a click.
fn draw_id(ui: &mut Ui, hash: &str, area: Rect, color: Color) -> bool {
    let id = short(hash);
    let line = ui.line as f32;
    let place = Rect::new(
        area.x,
        area.y + ((area.height - line) / 2.0).trunc(),
        ((columns(id) * ui.cell) as f32).min(area.width),
        line,
    );
    ui.label(id, place, color);
    underline(ui, place);
    let clicked = ui.is_clicked(HASH, id, place);
    if clicked {
        ui.copied = Some(hash.to_owned());
    }
    clicked
}

/// Returns true for a click that selects the commit.
fn draw_commit_row(
    ui: &mut Ui,
    commit: &Commit,
    (row, start): (Rect, f32),
    narrow: bool,
    is_selected: bool,
) -> bool {
    let theme = &ui.theme;
    let (background, mark) = (theme.memo_out, theme.run_border);
    let (text, muted, id_color) = if is_selected {
        (theme.accent_text, theme.accent_text, theme.heading)
    } else {
        (theme.text, theme.muted, theme.heading)
    };
    if commit.unpushed {
        ui.fill(row, background);
    }
    ui.list_row(row, is_selected);
    if commit.unpushed {
        let width = scaled(ui, 3);
        ui.fill(Rect { width, ..row }, mark);
    }
    let mut x = row.x + start;
    let time_left = row.right() - scaled(ui, TIME_LEFT);
    let gap = ui.cell as f32;
    // The right end of the title.
    let end = if narrow {
        time_left - gap
    } else {
        row.right() - scaled(ui, AUTHOR_LEFT) - gap
    };
    // The branches cannot hide the title of a narrow window.
    let refs_end = if narrow { (x + end) / 2.0 } else { end };
    for CommitRef { kind, name } in &commit.refs {
        let label = cut(name, REF_COLUMNS);
        let width = (columns(&label) * ui.cell) as f32 + 4.0 * ui.border as f32;
        if x + width > refs_end {
            break;
        }
        let look = ref_look(ui, *kind);
        x = draw_pill(ui, &label, x, row, look) + (2 * ui.border) as f32;
    }
    if !commit.refs.is_empty() {
        x += (2 * ui.border) as f32;
    }
    let place = |x: f32, right: f32| Rect {
        x,
        width: (right - x).max(0.0),
        ..row
    };
    ui.label(&commit.title, place(x, end), text);
    let copies = !narrow && {
        let id = row.right() - scaled(ui, ID_LEFT);
        ui.label(&commit.author, place(end + gap, id - gap), muted);
        draw_id(ui, &commit.hash, place(id, time_left - gap), id_color)
    };
    let time = ui.clock.text(commit.at, TimeFormat::Short);
    ui.label(&time, place(time_left, row.right()), muted);
    ui.is_clicked(COMMIT, &commit.title, row) && !copies
}

fn draw_file(ui: &mut Ui, file: &FileChange, row: Rect) {
    let (added, removed, text, muted) = (
        ui.theme.ok_text,
        ui.theme.err_text,
        ui.theme.text,
        ui.theme.muted,
    );
    let mut end = row.right();
    let mut parts = Vec::new();
    match file.lines {
        Some(lines) => {
            parts.push((format!("-{}", lines.removed), removed));
            parts.push((format!("+{}", lines.added), added));
        }
        None => parts.push(("binary".to_owned(), muted)),
    }
    for (label, color) in parts {
        let width = (columns(&label) * ui.cell) as f32;
        let area = Rect {
            x: end - width,
            width,
            ..row
        };
        ui.label(&label, area, color);
        end = area.x - ui.cell as f32;
    }
    let width = end - ui.cell as f32 - row.x;
    let path = cut_start(&path_text(&file.path), width as i32 / ui.cell);
    ui.label(&path, Rect { width, ..row }, text);
}

/// The background of a row that opens a web page. GitHub does not give an address for each row.
fn draw_link_row(ui: &mut Ui, name: &str, item: &str, url: &str, row: Rect) {
    if url.is_empty() {
        return;
    }
    ui.list_row(row, false);
    if ui.is_clicked(name, item, row) {
        ui.browsed = Some(url.to_owned());
    }
}

fn draw_pull_request(ui: &mut Ui, request: &PullRequest, row: Rect) {
    draw_link_row(ui, PULL_REQUESTS, &request.title, &request.url, row);
    let (text, muted) = (ui.theme.text, ui.theme.muted);
    let line = ui.line as f32;
    let first = Rect {
        y: row.y + ui.border as f32,
        height: line,
        ..row
    };
    let second = Rect {
        y: first.bottom(),
        ..first
    };
    draw_check(ui, request.checks, row.x + scaled(ui, 8), first);
    let x = row.x + scaled(ui, 26);
    let end = row.right() - ui.cell as f32;
    let width = end - x;
    ui.label(&request.title, Rect { x, width, ..first }, text);
    let half = width / 2.0;
    let most = ((half / ui.cell as f32) as usize).max(4);
    let branch = cut(&request.branch, most);
    let pill = (columns(&branch) * ui.cell + 4 * ui.border) as f32;
    let look = ref_look(ui, RefKind::Branch);
    draw_pill(ui, &branch, end - pill, second, look);
    let width = width - pill - ui.cell as f32;
    ui.label(&request.author, Rect { x, width, ..second }, muted);
}

fn draw_check_run(ui: &mut Ui, check: &CheckRun, row: Rect) {
    draw_link_row(ui, CHECKS, &check.name, &check.url, row);
    let (text, muted) = (ui.theme.text, ui.theme.muted);
    let cell = ui.cell as f32;
    draw_check(ui, Some(check.state), row.x + scaled(ui, 8), row);
    let is_running = check.state == CheckState::Running;
    let end = check.ended_at.or(is_running.then_some(ui.clock.now));
    let time = check.started_at.zip(end).map(|(start, end)| {
        let seconds = end.saturating_sub(start).max(0).unsigned_abs();
        duration_text(seconds * 1000)
    });
    let time = time.unwrap_or_default();
    let area = Rect {
        width: row.width - cell,
        ..row
    };
    label_right(ui, &time, area, muted);
    let end = area.right() - (columns(&time) + 1) as f32 * cell;
    let x = row.x + scaled(ui, 26);
    let branch = row.x + scaled(ui, 152);
    // Without space for the branch, the name has all of it.
    let has_branch = end - branch >= BRANCH_COLUMNS as f32 * cell;
    let width = if has_branch { branch - cell } else { end } - x;
    ui.label(&check.name, Rect { x, width, ..row }, text);
    if has_branch {
        let place = Rect {
            x: branch,
            width: end - branch,
            ..row
        };
        ui.label(&check.branch, place, muted);
    }
}

fn draw_release(ui: &mut Ui, release: &Release, row: Rect) {
    draw_link_row(ui, RELEASES, &release.tag, &release.url, row);
    let (text, muted, heading) = (ui.theme.text, ui.theme.muted, ui.theme.heading);
    let cell = ui.cell as f32;
    let time = release.at.map(|at| ui.clock.text(at, TimeFormat::Short));
    let time = time.unwrap_or_default();
    let area = Rect {
        width: row.width - cell,
        ..row
    };
    label_right(ui, &time, area, muted);
    let end = area.right() - (columns(&time) + 1) as f32 * cell;
    let x = row.x + scaled(ui, 8);
    let mut title = row.x + scaled(ui, 86);
    if end - title < NAME_COLUMNS as f32 * cell {
        title = title.min(x + (columns(&release.tag) + 1) as f32 * cell);
    }
    let width = title - x - cell;
    ui.label(&release.tag, Rect { x, width, ..row }, heading);
    let width = (end - title).max(0.0);
    let place = Rect {
        x: title,
        width,
        ..row
    };
    ui.label(&release.name, place, text);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_long_path_keeps_its_end() {
        assert_eq!(cut_start("src/ui/git.rs", 13), "src/ui/git.rs");
        assert_eq!(cut_start("src/ui/git.rs", 10), ".../git.rs");
        assert_eq!(cut("a-long-name", 8), "a-lon...");
        assert_eq!(short("61aa979cc"), "61aa979");
        assert_eq!(short("61a"), "61a");
    }
}
