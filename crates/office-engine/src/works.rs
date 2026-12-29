//! The work of to-dos in separate copies of the project: who may change it, the messages about it, and its way
//! into the project. `copies.rs` has the calls of Git. No call of Git runs while the floor holds its lock.

use std::path::PathBuf;
use std::sync::Arc;

use office_core::api::WorkChange;
use office_core::event::Activity;

use office_core::host::{MailTarget, WorkAction, WorkStatus};
use office_core::ids::{AgentId, TodoId};
use office_core::mail::{MailAuthor, MailForm, Topic};
use office_core::time;
use office_core::todo::{Todo, TodoError, TodoEvent, TodoEventKind, TodoStatus};
use office_core::transcript::{RecordBody, ToolCall, ToolState, WORK_RECEIVED, preview};
use office_core::work::{
    Approval, ChangePart, Changes, FileChange, FileLines, FileMode, Landing, LinePlace, WorkError,
    WorkNotice, WorkRecord, WorkReply, WorkSource, WorkState, check_text,
};

use crate::agent::{Agent, Origin};
use crate::copies::{Copies, CopyError, HandedIn, Prepared};
use crate::floor::{Shared, lock};
use crate::hooks::Event as HookEvent;
use crate::state::{Effect, State};
use crate::text;
use crate::work::takes_work;

fn error_text(error: impl std::fmt::Display) -> String {
    error.to_string()
}

fn in_progress(todo: &Todo) -> bool {
    todo.record.status == TodoStatus::InProgress
}

/// The team lead must get the message that the user approved the work.
fn is_approval(todo: &Todo) -> bool {
    let work = todo.record.work.as_ref();
    work.is_some_and(|work| work.notice == Some(WorkNotice::Approved))
}

impl State {
    fn task(&self, todo: TodoId) -> Result<&Todo, String> {
        let task = self.todos.get(todo);
        task.ok_or_else(|| TodoError::NotFound.to_string())
    }

    fn task_work(&self, todo: TodoId) -> Result<&WorkRecord, String> {
        let work = self.task(todo)?.record.work.as_ref();
        work.ok_or_else(|| WorkError::None(todo).to_string())
    }

    /// The work of a to-do that nobody approved.
    fn open_work(&self, todo: TodoId) -> Result<&WorkRecord, String> {
        let work = self.task_work(todo)?;
        if work.is_approved() {
            return Err(text::work_approved(todo));
        }
        if work.landing.is_some() {
            return Err(TodoError::WorkLanding(todo).to_string());
        }
        Ok(work)
    }

    /// The work of a to-do that waits for a review.
    fn ready_work(&self, todo: TodoId) -> Result<&WorkRecord, String> {
        let work = self.open_work(todo)?;
        if work.state != WorkState::ReadyForReview {
            return Err(text::work_not_ready(todo));
        }
        Ok(work)
    }

    /// Change the work of a to-do, and its status.
    fn edit_work<T>(
        &mut self,
        todo: TodoId,
        status: Option<(TodoStatus, MailAuthor)>,
        change: impl FnOnce(&mut WorkRecord) -> Result<T, String>,
    ) -> Result<T, String> {
        let mut work = self.task_work(todo)?.clone();
        let result = change(&mut work)?;
        self.set_work(todo, status, work)?;
        Ok(result)
    }

    fn set_work(
        &mut self,
        todo: TodoId,
        status: Option<(TodoStatus, MailAuthor)>,
        work: WorkRecord,
    ) -> Result<(), String> {
        let origin = work
            .approval
            .as_ref()
            .map_or("agent", |approval| approval.by.id());
        let change = |record: &mut office_core::todo::TodoRecord| {
            record.work = Some(work);
            if let Some((to, author)) = status
                && record.status != to
            {
                record.history.push(TodoEvent {
                    at: time::now(),
                    author,
                    kind: TodoEventKind::StatusChanged {
                        from: record.status,
                        to,
                    },
                });
                record.status = to;
            }
        };
        let todos = Arc::make_mut(&mut self.todos);
        todos.edit(todo, change).map_err(error_text)?;
        self.touch();
        self.log_tickets(origin);
        Ok(())
    }

    fn hook_work(&mut self, event: HookEvent, todo: TodoId, origin: &'static str) {
        if let Ok(work) = self.task_work(todo) {
            let mut item = serde_json::json!(work);
            item["todo_id"] = serde_json::json!(todo);
            self.hook(event, origin, item);
        }
    }

    /// The agent of the to-do, or the team lead.
    fn check_worker(&self, id: AgentId, todo: TodoId) -> Result<(), String> {
        let assignee = self.task(todo)?.record.assigned_to;
        if assignee == Some(id) || self.acting_team_lead() == Some(id) {
            Ok(())
        } else {
            Err(text::WORK_WORKER.to_owned())
        }
    }

    fn check_lead(&self, id: AgentId) -> Result<(), String> {
        if self.acting_team_lead() == Some(id) {
            Ok(())
        } else {
            Err(text::WORK_LEAD.to_owned())
        }
    }

    /// Nobody reviews the own work, except the team lead.
    fn check_reviewer(&self, id: AgentId, todo: TodoId) -> Result<(), String> {
        if self.task(todo)?.record.assigned_to != Some(id) || self.acting_team_lead() == Some(id) {
            Ok(())
        } else {
            Err(text::WORK_OWN.to_owned())
        }
    }

    fn hide_for(&self, id: AgentId, text: &str) -> String {
        let agent = self.agent(id);
        agent.map_or_else(|| text.to_owned(), |agent| agent.hide(text))
    }

    /// Check a start. The result is the title, and the work if the to-do has one.
    fn check_start(
        &self,
        id: AgentId,
        todo: TodoId,
    ) -> Result<(String, Option<WorkRecord>), String> {
        let task = self.task(todo)?;
        self.check_worker(id, todo)?;
        let record = &task.record;
        if record.assigned_to.is_none() {
            return Err(text::WORK_NOBODY.to_owned());
        }
        if matches!(record.status, TodoStatus::Completed | TodoStatus::Cancelled) {
            return Err(text::WORK_ENDED.to_owned());
        }
        if record.work.is_some() {
            self.open_work(todo)?;
        }
        Ok((record.title.clone(), record.work.clone()))
    }

    /// The agent handed in the work. The team lead gets a message, or the user a mail.
    fn hand_in(
        &mut self,
        id: AgentId,
        todo: TodoId,
        handed: HandedIn,
        summary: &str,
    ) -> Result<(), String> {
        self.open_work(todo)?;
        let summary = self.hide_for(id, summary);
        let recipient = self.acting_team_lead();
        let author = self.author(id)?;
        self.edit_work(
            todo,
            Some((TodoStatus::InProgress, author.clone())),
            |work| {
                work.state = WorkState::ReadyForReview;
                work.head = Some(handed.head);
                work.base = handed.base;
                work.summary = summary;
                work.notice = Some(WorkNotice::Review);
                Ok(())
            },
        )?;
        self.record_todo_event(todo, time::now(), author, TodoEventKind::WorkSubmitted);
        if recipient == Some(id) || self.work_reader(todo).is_none() {
            self.mail_review(id, todo)?;
        }
        self.emit(id, Activity::SubmitWork { todo, recipient });
        self.hook_work(HookEvent::WorkSubmitted, todo, "agent");
        Ok(())
    }

    /// Nobody else can review the work, so the user gets it.
    fn mail_review(&mut self, id: AgentId, todo: TodoId) -> Result<(), String> {
        let task = self.task(todo)?;
        let target = MailTarget::New {
            subject: task.record.title.clone(),
            topic: Some(Topic::Todo(todo)),
        };
        let form = MailForm {
            body: self.task_work(todo)?.summary.clone(),
            ..MailForm::default()
        };
        self.send_mail(id, target, form, Vec::new())?;
        self.edit_work(todo, None, |work| {
            work.notice = None;
            Ok(())
        })
    }

    /// The team lead left or is away, so the user gets the work that waits for a review. A message about an
    /// approval waits for the team lead. If nobody is left, a new agent does not need it.
    pub fn settle_reviews(&mut self) {
        if self.save_fails() {
            return;
        }
        if self.team_lead().is_none() {
            let old: Vec<TodoId> = {
                let old = self.todos.iter().filter(|task| is_approval(task));
                old.map(Todo::id).collect()
            };
            for todo in old {
                let forgotten = self.edit_work(todo, None, |work| {
                    work.notice = None;
                    Ok(())
                });
                if let Err(error) = forgotten {
                    self.notice(error);
                }
            }
        }
        let lost = |task: &Todo| {
            let work = task.record.work.as_ref()?;
            let waits = work.notice == Some(WorkNotice::Review);
            let agent = task
                .record
                .assigned_to
                .filter(|_| waits && in_progress(task))?;
            self.work_reader(task.id())
                .is_none()
                .then_some((agent, task.id()))
        };
        let lost: Vec<_> = self.todos.iter().filter_map(lost).collect();
        for (agent, todo) in lost {
            if let Err(error) = self.mail_review(agent, todo) {
                self.notice(error);
            }
        }
    }

    /// The work goes back to its agent.
    fn send_back(&mut self, todo: TodoId, by: MailAuthor, text: String) -> Result<(), String> {
        self.ready_work(todo)?;
        let origin = by.id();
        let by_user = by == MailAuthor::User;
        self.edit_work(todo, Some((TodoStatus::InProgress, by.clone())), |work| {
            work.send_back(by.clone(), text).map_err(error_text)
        })?;
        self.record_todo_event(todo, time::now(), by, TodoEventKind::WorkSentBack);
        if by_user {
            self.answer_with_review(todo);
        }
        // It also starts an agent that failed before.
        let target = self
            .task(todo)?
            .record
            .assigned_to
            .and_then(|id| self.agent(id))
            .filter(|agent| agent.unavailable().is_none() && agent.question.is_none())
            .map(|agent| agent.id);
        if let Some(target) = target {
            self.start(target);
        }
        self.hook_work(HookEvent::WorkSentBack, todo, origin);
        Ok(())
    }

    // The messages about the work.

    /// The agent that gets the message about a work.
    fn work_reader(&self, todo: TodoId) -> Option<AgentId> {
        let task = self.todos.get(todo)?;
        let assignee = task.record.assigned_to;
        match task.record.work.as_ref()?.notice.as_ref()? {
            WorkNotice::Review => self.acting_team_lead().filter(|id| Some(*id) != assignee),
            WorkNotice::Returned { .. } | WorkNotice::Conflict { .. } => assignee,
            WorkNotice::Approved => self.acting_team_lead(),
        }
    }

    /// The first work with a message for this agent. It is on the disk already.
    pub fn work_candidate(&self, agent: &Agent) -> Option<TodoId> {
        if self.save_fails() || agent.claim.is_some() || !takes_work(agent) {
            return None;
        }
        let waits = |task: &&Todo| {
            (in_progress(task) || is_approval(task))
                && self.work_reader(task.id()) == Some(agent.id)
                && self.is_work_saved(task)
        };
        self.todos.iter().find(waits).map(Todo::id)
    }

    fn is_work_saved(&self, task: &Todo) -> bool {
        let saved = self.saved_todos().get(task.id());
        let notice = |task: &Todo| Some(task.record.work.as_ref()?.notice.clone());
        saved.is_some_and(|saved| notice(saved) == notice(task))
    }

    pub fn deliver_work(&mut self, id: AgentId) {
        let todo = self
            .agent(id)
            .filter(|agent| agent.is_ready())
            .and_then(|agent| self.work_candidate(agent));
        let Some(task) = todo.and_then(|todo| self.todos.get(todo)) else {
            return;
        };
        let (todo, title) = (task.id(), task.record.title.clone());
        let Some(work) = &task.record.work else {
            return;
        };
        let prompt = match &work.notice {
            None => return,
            Some(WorkNotice::Review) => {
                let name = task.record.assigned_to.and_then(|id| self.name_of(id));
                text::review_prompt(todo, &title, name.as_deref(), &work.summary)
            }
            Some(WorkNotice::Returned { by, text, comments }) => {
                let comments = comments.iter().filter_map(|id| work.comment(*id));
                text::returned_prompt(todo, &title, by, text, comments)
            }
            Some(WorkNotice::Conflict { files }) => {
                text::conflict_prompt(todo, &title, &work.target, files)
            }
            Some(WorkNotice::Approved) => text::approved_prompt(todo, &title, &work.target),
        };
        if let Err(error) = self.submit(id, &prompt, Origin::Event, None) {
            // The message still waits.
            self.set_status(id, error);
            return;
        }
        let delivered = self.edit_work(todo, None, |work| {
            work.notice = None;
            Ok(())
        });
        if let Err(error) = delivered {
            self.notice(error);
        }
        let mut call = ToolCall::new(WORK_RECEIVED, ToolState::Done);
        call.preview = preview(&format!("#{todo}: {title}"));
        if let Some(agent) = self.agent_mut(id) {
            let body = RecordBody::Tool(call);
            agent.transcript.push(Some(time::now()), body);
        }
    }

    /// The works that go away with a to-do.
    pub fn removed_works(&self, todo: TodoId) -> Result<Vec<WorkRecord>, TodoError> {
        let tasks = self.todos.subtree(todo);
        let works = tasks.filter_map(|task| Some((task.id(), task.record.work.clone()?)));
        works
            .map(|(id, work)| match work.landing {
                Some(_) => Err(TodoError::WorkLanding(id)),
                None => Ok(work),
            })
            .collect()
    }

    /// An agent can remove only work that the project has.
    pub fn check_removal(&self, todo: TodoId) -> Result<(), String> {
        let mut tasks = self.todos.subtree(todo);
        match tasks.find(|task| task.open_work().is_some()) {
            Some(task) => Err(text::work_not_removed(task.id())),
            None => Ok(()),
        }
    }

    fn finish_landing(&mut self, todo: TodoId) -> Result<(), String> {
        let agent = self.task(todo)?.record.assigned_to;
        let author = self
            .task_work(todo)?
            .landing
            .as_ref()
            .ok_or_else(|| text::work_not_ready(todo))?
            .approval
            .by
            .clone();
        let by_user = self.edit_work(
            todo,
            Some((TodoStatus::Completed, author.clone())),
            |work| {
                let Some(landing) = work.landing.take() else {
                    return Err(text::work_not_ready(todo));
                };
                let by_user = landing.approval.by == MailAuthor::User;
                work.state = WorkState::Approved;
                work.approval = Some(landing.approval);
                work.notice = None;
                Ok(by_user)
            },
        )?;
        self.record_todo_event(todo, time::now(), author, TodoEventKind::WorkApproved);
        if let Some(agent) = agent.or_else(|| self.acting_team_lead()) {
            self.emit(agent, Activity::ApproveWork { todo });
        }
        let origin = if by_user { "user" } else { "agent" };
        self.hook_work(HookEvent::WorkApproved, todo, origin);
        if let Some(task) = self.todos.get(todo) {
            self.hook(
                HookEvent::TodoCompleted,
                origin,
                self.todos.json(task, true),
            );
        }
        if !by_user {
            return Ok(());
        }
        self.answer_with_review(todo);
        // The order for a report tells it too.
        if self.team_lead().is_none() || self.has_report_request(todo) {
            return Ok(());
        }
        self.edit_work(todo, None, |work| {
            work.notice = Some(WorkNotice::Approved);
            Ok(())
        })
    }
}

// These functions wait for Git and for the disk. They must not run in the thread of the user interface.
impl Shared {
    /// Git, if the user has it. The user can also install it while the office runs.
    fn copies_of_work(&self) -> Result<Arc<Copies>, String> {
        let mut copies = lock(&self.works);
        if let Some(copies) = &*copies {
            return Ok(Arc::clone(copies));
        }
        let runtime = self.common.runtime.clone();
        let new = Copies::new(&self.environment, runtime, &self.project, &self.folder);
        let new = Arc::new(new.map_err(error_text)?);
        *copies = Some(Arc::clone(&new));
        Ok(new)
    }

    /// Change the to-dos, and wait until the change is on the disk.
    pub fn change_saved<T>(
        &self,
        change: impl FnOnce(&mut State) -> Result<T, String>,
    ) -> Result<T, String> {
        let changed = self.change_open(|state| Ok::<_, String>((change(state)?, state.new_mark())));
        let (value, mark) = changed?;
        self.wait_saved(mark, text::NOT_SAVED)?;
        Ok(value)
    }

    /// Something for an agent. One change of a work runs at a time.
    pub fn agent_work(
        &self,
        id: AgentId,
        todo: TodoId,
        action: WorkAction,
    ) -> Result<WorkStatus, String> {
        if action == WorkAction::Get {
            return self.read_work(todo);
        }
        let _turn = lock(&self.work_turn);
        match action {
            WorkAction::Start => return self.start_work(id, todo),
            WorkAction::Get => {}
            WorkAction::Update => return self.update_work(id, todo),
            WorkAction::Submit { summary } => {
                check_text(&summary).map_err(error_text)?;
                let work = {
                    let state = self.lock();
                    state.check_worker(id, todo)?;
                    state.open_work(todo)?.clone()
                };
                let handed = self.copies_of_work()?.hand_in(&work);
                let handed = handed.map_err(error_text)?;
                self.change_saved(|state| state.hand_in(id, todo, handed, &summary))?;
            }
            WorkAction::Reply { comment, text } => self.change_saved(|state| {
                state.check_worker(id, todo)?;
                state.open_work(todo)?;
                let reply = WorkReply {
                    author: state.author(id)?,
                    at: time::now(),
                    text: state.hide_for(id, &text),
                };
                state.edit_work(todo, None, |work| {
                    work.reply(comment, reply).map_err(error_text)
                })
            })?,
            WorkAction::Comment {
                file,
                side,
                line,
                text,
            } => {
                check_text(&text).map_err(error_text)?;

                let work = {
                    let state = self.lock();
                    state.check_reviewer(id, todo)?;
                    state.ready_work(todo)?.clone()
                };
                let place = self.copies_of_work()?.line(&work, &file, side, line);
                let place = place.map_err(error_text)?;
                self.change_saved(|state| {
                    let text = state.hide_for(id, &text);
                    let author = state.author(id)?;
                    state.add_comment(todo, author, place, text)
                })?;
            }
            WorkAction::SendBack { text } => self.change_saved(|state| {
                state.check_lead(id)?;
                let text = state.hide_for(id, &text);
                let author = state.author(id)?;
                state.send_back(todo, author, text)
            })?,
            WorkAction::Approve { authority } => {
                check_text(&authority).map_err(|_| text::WORK_AUTHORITY)?;
                let by = {
                    let state = self.lock();
                    state.check_lead(id)?;
                    state.author(id)?
                };
                self.approve_work(todo, by, Some(authority))?;
            }
        }
        let work = self.lock().task_work(todo)?.clone();
        Ok(WorkStatus::new(work, None))
    }

    fn start_work(&self, id: AgentId, todo: TodoId) -> Result<WorkStatus, String> {
        let (title, old) = self.lock().check_start(id, todo)?;
        let copies = self.copies_of_work()?;
        if let Some(work) = old {
            let path = copies.work_folder(&work.branch);
            let path = path.map_err(|error| match error {
                CopyError::Gone(path) => text::copy_gone(&path, &work.branch),
                error => error.to_string(),
            })?;
            return Ok(WorkStatus::new(work, Some(path)));
        }
        let started = copies.start(todo, &title).map_err(error_text)?;
        let branch = started.branch.clone();
        let work = WorkRecord::new(started.branch, started.target, started.base);
        let saved = copies
            .work_folder(&branch)
            .map_err(error_text)
            .and_then(|path| {
                self.change_saved(|state| {
                    // The user can have changed the to-do since then.
                    let (_, old) = state.check_start(id, todo)?;
                    if old.is_some() {
                        return Err(text::WORK_CHANGED.to_owned());
                    }
                    let author = state.author(id)?;
                    state.set_work(
                        todo,
                        Some((TodoStatus::InProgress, author.clone())),
                        work.clone(),
                    )?;
                    state.record_todo_event(todo, time::now(), author, TodoEventKind::WorkStarted);
                    Ok(())
                })?;
                Ok(WorkStatus::new(work, Some(path)))
            });
        // A save that was only slow keeps the work.
        let is_used = self
            .lock()
            .todos
            .iter()
            .any(|task| has_branch(task, &branch));
        if saved.is_err()
            && !is_used
            && let Err(error) = copies.remove(&branch, true)
        {
            self.lock().notice(text::copy_not_removed(&branch, &error));
        }
        saved
    }

    /// The folder for a background job in the copy of a to-do.
    pub fn job_folder(&self, todo: TodoId) -> Result<PathBuf, String> {
        let work = self.lock().open_work(todo)?.clone();
        let folder = self.copies_of_work()?.work_folder(&work.branch);
        folder.map_err(error_text)
    }

    fn update_work(&self, id: AgentId, todo: TodoId) -> Result<WorkStatus, String> {
        let work = {
            let state = self.lock();
            state.check_worker(id, todo)?;
            state.open_work(todo)?.clone()
        };
        let copies = self.copies_of_work()?;

        let conflicts = copies.update(&work).map_err(error_text)?;
        let path = copies.work_folder(&work.branch).map_err(error_text)?;
        // The agent must hand it in again, because the review did not see this state.
        let work = self.change_saved(|state| {
            state.open_work(todo)?;
            let author = state.author(id)?;
            state.edit_work(todo, Some((TodoStatus::InProgress, author)), |work| {
                work.state = WorkState::InProgress;
                if work.notice == Some(WorkNotice::Review) {
                    work.notice = None;
                }
                Ok(work.clone())
            })
        })?;
        Ok(WorkStatus {
            conflicts,
            ..WorkStatus::new(work, Some(path))
        })
    }

    fn read_work(&self, todo: TodoId) -> Result<WorkStatus, String> {
        let copies = self.copies_of_work()?;
        let (work, (files, not_committed)) =
            self.with_work(todo, |work| copies.work_files(work))?;
        let path = (!work.is_approved()).then(|| copies.work_folder(&work.branch));
        let path = path.transpose().map_err(error_text)?;
        Ok(WorkStatus {
            files: Some(files),
            not_committed,
            ..WorkStatus::new(work, path)
        })
    }

    /// Read a work with Git. An approval at the same time takes the copy away, so then read it again.
    fn with_work<T>(
        &self,
        todo: TodoId,
        read: impl Fn(&WorkRecord) -> Result<T, CopyError>,
    ) -> Result<(WorkRecord, T), String> {
        loop {
            let work = self.lock().task_work(todo)?.clone();
            match read(&work) {
                Ok(value) => return Ok((work, value)),
                Err(error) => {
                    if self.lock().task_work(todo)?.state == work.state {
                        return Err(error.to_string());
                    }
                }
            }
        }
    }

    pub fn changes(&self, source: WorkSource) -> Result<Changes, String> {
        let copies = self.copies_of_work()?;
        match source {
            WorkSource::Project => copies.project_changes().map_err(error_text),
            WorkSource::Todo(todo) => {
                let changes = self.with_work(todo, |work| copies.work_changes(work))?;
                Ok(changes.1)
            }
        }
    }

    pub fn changed_file(
        &self,
        source: WorkSource,
        part: &ChangePart,
        file: &FileChange,
        mode: FileMode,
    ) -> Result<FileLines, String> {
        let copies = self.copies_of_work()?;
        match source {
            WorkSource::Project => copies.file(None, part, file, mode).map_err(error_text),
            WorkSource::Todo(todo) => {
                let read = |work: &WorkRecord| copies.file(Some(work), part, file, mode);
                Ok(self.with_work(todo, read)?.1)
            }
        }
    }

    /// Something for the user.
    pub fn user_work(&self, todo: TodoId, change: WorkChange) -> Result<(), String> {
        let _turn = lock(&self.work_turn);
        match change {
            WorkChange::Comment { place, text } => {
                self.change_saved(|state| state.add_comment(todo, MailAuthor::User, place, text))
            }
            WorkChange::EditComment { comment, text } => self.change_saved(|state| {
                state.open_work(todo)?;
                state.edit_work(todo, None, |work| {
                    work.change_comment(comment, text).map_err(error_text)
                })
            }),
            WorkChange::SendBack { text } => {
                self.change_saved(|state| state.send_back(todo, MailAuthor::User, text))
            }
            WorkChange::Approve => self.approve_work(todo, MailAuthor::User, None),
        }
    }

    // The approval. The turn must be held.

    fn approve_work(
        &self,
        todo: TodoId,
        by: MailAuthor,
        authority: Option<String>,
    ) -> Result<(), String> {
        let copies = self.copies_of_work()?;
        let lands = self.lock().task_work(todo)?.landing.is_some();
        if lands && self.settle_landing(&copies, todo)? {
            // The end of an earlier approval was not on the disk.
            return Ok(());
        }
        let (work, title) = {
            let state = self.lock();
            let title = state.task(todo)?.record.title.clone();
            (state.ready_work(todo)?.clone(), title)
        };
        let Prepared { base, from, to } = match copies.prepare(&work, &title) {
            Ok(prepared) => prepared,
            Err(CopyError::Conflict(files)) => {
                let error = CopyError::Conflict(files.clone()).to_string();
                self.change_saved(|state| {
                    state.ready_work(todo)?;
                    state.edit_work(todo, Some((TodoStatus::InProgress, by.clone())), |work| {
                        work.state = WorkState::InProgress;
                        work.notice = Some(WorkNotice::Conflict { files });
                        Ok(())
                    })?;
                    if by == MailAuthor::User {
                        // There is nothing to decide before the agent hands it in again.
                        state.answer_with_review(todo);
                    }
                    Ok(())
                })?;
                return Err(error);
            }
            Err(error) => return Err(error.to_string()),
        };
        let landing = Landing {
            from,
            to,
            approval: Approval {
                by,
                at: time::now(),
                authority,
            },
        };
        self.change_saved(|state| {
            if state.ready_work(todo)?.head != work.head {
                return Err(text::WORK_CHANGED.to_owned());
            }
            state.edit_work(todo, None, |work| {
                work.landing = Some(landing.clone());
                work.base = base;
                Ok(())
            })
        })?;
        let head = work.head.as_deref().unwrap_or(&work.base);
        let landed = copies
            .keep(&work.branch, head)
            .and_then(|()| copies.land(&work.target, &landing.from, &landing.to));
        if let Err(error) = landed {
            self.give_up_landing(&copies, todo, &work)?;
            return Err(error.to_string());
        }
        self.change_saved(|state| state.finish_landing(todo))?;
        self.remove_approved(&copies, &work.branch);
        Ok(())
    }

    fn give_up_landing(
        &self,
        copies: &Copies,
        todo: TodoId,
        work: &WorkRecord,
    ) -> Result<(), String> {
        let forgotten = copies.forget(&work.branch).map_err(error_text);
        self.change_saved(|state| {
            state.edit_work(todo, None, |work| {
                work.landing = None;
                Ok(())
            })
        })?;
        forgotten
    }

    /// Finish an approval that was interrupted. The result is false if the project does not have the work:
    /// then the project folder is as before.
    fn settle_landing(&self, copies: &Copies, todo: TodoId) -> Result<bool, String> {
        let work = self.lock().task_work(todo)?.clone();
        let Some(landing) = &work.landing else {
            return Ok(false);
        };
        let landed = match copies.has_landed(&work.target, &landing.to) {
            Err(CopyError::NoBranch(_)) => false,
            landed => landed.map_err(error_text)?,
        };
        if landed {
            self.change_saved(|state| state.finish_landing(todo))?;
            self.remove_approved(copies, &work.branch);
        } else {
            let undone = copies.undo(&work.target, &landing.from, &landing.to);
            undone.map_err(error_text)?;
            self.give_up_landing(copies, todo, &work)?;
        }
        Ok(landed)
    }

    /// The project has the work, so its copy goes away. It stays if the agent changed it after that.
    fn remove_approved(&self, copies: &Copies, branch: &str) {
        let path = copies.copy(branch);
        if let Err(error) = self.stop_copy_jobs(&path) {
            self.lock().notice(text::copy_not_removed(branch, &error));
            return;
        }
        match copies.remove(branch, false) {
            Ok(true) => {}
            Ok(false) => self.lock().notice(text::copy_stays(&copies.copy(branch))),
            Err(error) => self.lock().notice(text::copy_not_removed(branch, &error)),
        }
    }

    /// The user or an agent deleted these works with their to-dos.
    pub fn remove_works(&self, works: &[WorkRecord], mark: u64) {
        if self.wait_saved(mark, text::NOT_SAVED).is_err() {
            // The to-dos are back, and the user has the notice about it.
            return;
        }
        let _turn = lock(&self.work_turn);
        let copies = match self.copies_of_work() {
            Ok(copies) => copies,
            Err(error) => return self.lock().notice(error),
        };
        for WorkRecord { branch, .. } in works {
            let path = copies.copy(branch);
            if let Err(error) = self.stop_copy_jobs(&path) {
                self.lock().notice(text::copy_not_removed(branch, &error));
                continue;
            }
            let removed = copies.remove(branch, true);
            if let Err(error) = removed.and_then(|_| copies.forget(branch)) {
                self.lock().notice(text::copy_not_removed(branch, &error));
            }
        }
    }

    /// Finish what the last end of the app interrupted. It runs one time, when the floor opens.
    pub fn settle_works(&self) {
        let _turn = lock(&self.work_turn);
        let works: Vec<(TodoId, WorkRecord)> = {
            let state = self.lock();
            let work = |task: &Todo| Some((task.id(), task.record.work.clone()?));
            state.todos.iter().filter_map(work).collect()
        };
        let names = Copies::all(&self.folder);
        if works.is_empty() && names.as_ref().is_ok_and(Vec::is_empty) {
            // This project does not need Git.
            return;
        }
        let settled = names.map_err(error_text).and_then(|names| {
            let copies = self.copies_of_work()?;
            for (todo, work) in &works {
                if work.landing.is_none() {
                    continue;
                }
                match self.settle_landing(&copies, *todo) {
                    Ok(true) => {}
                    Ok(false) => self.lock().notice(text::work_not_landed(*todo)),
                    Err(error) => self.lock().notice(text::landing_failed(*todo, &error)),
                }
            }
            for name in names {
                let owner = {
                    let state = self.lock();
                    let owner = state.todos.iter().find(|task| has_branch(task, &name));
                    owner.map(|task| task.open_work().is_some())
                };
                // Without an owner it is from a start or from a deletion that was interrupted.
                if owner != Some(true) {
                    self.remove_approved(&copies, &name);
                }
            }
            Ok(())
        });
        if let Err(error) = settled {
            self.lock().notice(error);
        }
    }
}

fn has_branch(task: &Todo, branch: &str) -> bool {
    let work = task.record.work.as_ref();
    work.is_some_and(|work| work.branch == branch)
}

impl State {
    fn add_comment(
        &mut self,
        todo: TodoId,
        author: MailAuthor,
        place: LinePlace,
        text: String,
    ) -> Result<(), String> {
        self.ready_work(todo)?;
        self.edit_work(todo, None, |work| {
            let added = work.add_comment(author, time::now(), place, text);
            added.map(|_| ()).map_err(error_text)
        })
    }

    /// The works of deleted to-dos go away after the deletion is on the disk.
    pub fn drop_works(&mut self, works: Vec<WorkRecord>) {
        if !works.is_empty() {
            let mark = self.new_mark();
            self.effects.push(Effect::RemoveWork { works, mark });
        }
    }
}
