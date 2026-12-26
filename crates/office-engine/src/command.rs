//! What the user and the agents can change: agents, prompts, questions and messages.

use office_core::agent::{AWAY_USER_HINT, AgentError, Desk, ProcessState, TurnState};
use office_core::api::{AgentForm, Outcome};
use office_core::content::check_skills;
use office_core::floor::{InitialPrompt, PresentedFile, QueuedMessage};
use office_core::harness::{AUTO_COMPACT_MAX, AgentConfig, Harness, PI_MODEL_SEPARATOR, Thinking};
use office_core::host::{AgentEdit, PresentKind};
use office_core::ids::{AgentId, MessageId, QuestionId};
use office_core::question::{Answer, DismissReason, Question, QuestionItem};
use office_core::text::{clean_name, has_control_characters};
use office_core::time;
use office_core::transcript::RecordBody;
use std::path::{Path, PathBuf};

use crate::agent::{Agent, Origin, SteerOrigin};
use crate::state::State;
use crate::text::{self, status};

const MESSAGE_LIMIT: usize = 16;
const CONFIG_ERROR: &str = "Invalid agent configuration";

type Done = Result<Outcome, String>;

impl State {
    fn check_form(&self, agent: Option<AgentId>, form: &AgentForm) -> Result<(), AgentError> {
        if clean_name(&form.name).is_none() {
            return Err(AgentError::Name);
        }
        if form.compact_threshold > AUTO_COMPACT_MAX {
            return Err(AgentError::Threshold);
        }
        if has_control_characters(&form.initial_prompt) {
            return Err(AgentError::InitialPrompt);
        }
        if !check_skills(&form.skills) {
            return Err(AgentError::Skills);
        }
        let Some(parent) = form.parent else {
            return Ok(());
        };
        if self.agent(parent).is_none() {
            return Err(AgentError::UnknownParent);
        }
        if agent.is_some_and(|agent| self.is_in_tree(parent, agent)) {
            return Err(AgentError::ParentCycle);
        }
        Ok(())
    }

    pub fn check_hire(&self, desk: Option<Desk>, form: &AgentForm) -> Result<Desk, String> {
        let without_parent = AgentForm {
            parent: None,
            ..form.clone()
        };
        self.check_form(None, &without_parent)
            .map_err(|error| error.to_string())?;
        let free = self
            .free_desk()
            .ok_or_else(|| AgentError::NoDesk.to_string())?;
        if desk.is_some_and(|desk| !self.desk_is_free(desk)) {
            return Err(AgentError::DeskTaken.to_string());
        }
        self.check_form(None, form)
            .map_err(|error| error.to_string())?;
        Ok(desk.unwrap_or(free))
    }

    pub fn hire(&mut self, desk: Option<Desk>, form: AgentForm) -> Done {
        let desk = self.check_hire(desk, &form)?;
        let id = AgentId::after(self.last_agent).ok_or(text::AGENT_IDS)?;
        self.last_agent = Some(id);
        self.add_agent(Agent::hire(id, desk, form));
        self.selected = Some(id);
        self.start(id);
        self.update_reporting();
        Ok(Outcome::Hired(id))
    }

    /// The new configuration, if the edit changes it.
    pub fn check_edit(&self, id: AgentId, form: &AgentForm) -> Result<Option<AgentConfig>, String> {
        let agent = self.agent(id).ok_or(text::UNKNOWN_AGENT)?;
        self.check_form(Some(id), form)
            .map_err(|error| error.to_string())?;
        if form.config == agent.config {
            return Ok(None);
        }
        if agent.check.is_some() {
            return self.check_available(id).map(|()| None);
        }
        if agent.has_conversation_work() {
            return Err(text::EDIT_BUSY.to_owned());
        }
        Ok(Some(form.config.clone()))
    }

    pub fn edit(&mut self, id: AgentId, form: AgentForm) -> Done {
        let config = self.check_edit(id, &form)?;
        let agent = self.agent_mut(id).ok_or(text::UNKNOWN_AGENT)?;
        agent.set_instructions(form.initial_prompt);
        if let Some(name) = clean_name(&form.name) {
            agent.name = name.to_owned();
        }
        agent.parent = form.parent;
        agent.avatar = form.avatar;
        if agent.compact_threshold != form.compact_threshold {
            agent.compact_threshold = form.compact_threshold;
            agent.auto_compact_attempted = false;
            agent.compact_wake = true;
        }
        agent.skills = form.skills;
        agent.auto_claim_todos = form.auto_claim_todos;
        agent.todo_failed = false;
        if let Some(config) = config {
            let same_harness = agent.config.harness() == config.harness();
            agent.config = config;
            if same_harness {
                agent.auto_compact_attempted = false;
                self.restart(id);
            } else {
                // Harnesses store conversations in different forms, so the new one starts empty.
                self.reset(id)?;
            }
        }
        self.update_reporting();
        Ok(Outcome::Done)
    }

    fn restart(&mut self, id: AgentId) {
        let process = match self.agent(id) {
            Some(agent) if agent.away.is_some() => ProcessState::Failed,
            _ => ProcessState::Sleeping,
        };
        self.stop(id, process, None);
        self.start(id);
    }

    pub fn reset(&mut self, id: AgentId) -> Done {
        let agent = self.agent(id).ok_or(text::UNKNOWN_AGENT)?;
        if agent.has_conversation_work() {
            return Err(text::RESET_BUSY.to_owned());
        }
        self.release_claim(id);
        self.release_ticket(id);
        self.drop_messages(id);
        if let Some(agent) = self.agent_mut(id) {
            agent.session = None;
            agent.transcript.clear();
            agent.files.clear();
            agent.side_questions.clear();
            agent.notices.clear();
            agent.context = Default::default();
            agent.auto_compact_attempted = false;
            agent.todo_failed = false;
            if let Some(instructions) = &mut agent.instructions {
                instructions.revision += 1;
            }
        }
        self.restart(id);
        Ok(Outcome::Done)
    }

    /// Hide the agent and all below it. They go away for ever after the save.
    pub fn fire(&mut self, root: AgentId) -> Done {
        let agent = self.agent(root).ok_or(text::UNKNOWN_AGENT)?;
        if agent.turn.is_busy() {
            return Err(text::FIRE_BUSY.to_owned());
        }
        let tree: Vec<AgentId> = self
            .ids()
            .into_iter()
            .filter(|id| self.is_in_tree(*id, root))
            .collect();
        let works = |id: &AgentId| self.agent(*id).is_some_and(Agent::has_conversation_work);
        if tree.iter().any(works) {
            return Err(text::FIRE_TREE_BUSY.to_owned());
        }
        for id in &tree {
            self.release_claim(*id);
            self.release_ticket(*id);
            self.drop_messages(*id);
            self.stop(*id, ProcessState::Sleeping, None);
        }
        self.urgent = true;
        for id in &tree {
            if let Some(agent) = self.agent_mut(*id) {
                agent.side_questions.clear();
                agent.leaving = true;
            }
        }
        if self.selected.is_none_or(|id| tree.contains(&id)) {
            self.selected = self.ids().first().copied();
        }
        self.update_reporting();
        Ok(Outcome::Done)
    }

    pub fn select(&mut self, id: AgentId) -> Done {
        self.agent(id).ok_or(text::UNKNOWN_AGENT)?;
        self.selected = Some(id);
        self.touch();
        Ok(Outcome::Done)
    }

    /// The checks before each command that needs a free agent.
    fn check_command(&self, id: AgentId) -> Result<(), String> {
        let agent = self.agent(id).ok_or(text::UNKNOWN_AGENT)?;
        if let Some(error) = agent.unavailable() {
            let hint = if agent.away.is_some() {
                AWAY_USER_HINT
            } else {
                ""
            };
            return Err(format!("{error}{hint}"));
        }
        if agent.question.is_some() {
            return Err(status::QUESTION.to_owned());
        }
        Ok(())
    }

    pub fn compact_command(&mut self, id: AgentId, instructions: Option<String>) -> Done {
        self.check_command(id)?;
        self.compact(id, instructions).map(|()| Outcome::Done)
    }

    pub fn cancel(&mut self, id: AgentId) -> Done {
        self.check_command(id)?;
        let agent = self.agent_mut(id).ok_or(text::UNKNOWN_AGENT)?;
        match agent.turn {
            TurnState::Compacting => return Err(text::WAIT_FOR_COMPACTION.to_owned()),
            TurnState::Redirecting => {
                agent.turn = TurnState::Cancelling;
                agent.set_status(status::CANCELLING);
                self.return_waiting(id);
            }
            TurnState::Active => {
                let session = agent.session_live.as_mut().ok_or(text::NOT_CANCELLED)?;
                session
                    .cancel()
                    .map_err(|_| text::NOT_CANCELLED.to_owned())?;
                agent.turn = TurnState::Cancelling;
                agent.set_status(status::CANCELLING);
            }
            // The prompt still waits for the start of the harness.
            TurnState::Idle => self.return_waiting(id),
            TurnState::Cancelling => {}
        }
        Ok(Outcome::Done)
    }

    pub fn prompt(&mut self, id: AgentId, prompt: String) -> Done {
        self.check_command(id)?;
        if prompt.trim().is_empty() {
            return Err(text::PROMPT_EMPTY.to_owned());
        }
        let agent = self.agent_mut(id).ok_or(text::UNKNOWN_AGENT)?;
        match agent.turn {
            TurnState::Idle => {
                self.enqueue(id, prompt, Origin::User);
                // It also starts an agent that failed before.
                self.start(id);
                self.send_next(id);
            }
            TurnState::Active => {
                let session = agent.session_live.as_mut().ok_or(text::NOT_READY)?;
                if session.can_steer() {
                    self.steer(id, &prompt, SteerOrigin::User)?;
                } else {
                    session
                        .cancel()
                        .map_err(|_| text::NOT_REDIRECTED.to_owned())?;
                    agent.turn = TurnState::Redirecting;
                    agent.set_status(status::REDIRECTING);
                    self.enqueue(id, prompt, Origin::User);
                }
            }
            TurnState::Cancelling | TurnState::Redirecting | TurnState::Compacting => {
                return Err(text::WAIT_FOR_STOP.to_owned());
            }
        }
        Ok(Outcome::Done)
    }

    /// Text that no turn took goes back to the message box.
    pub fn take_unsent(&mut self, id: AgentId) -> Done {
        let agent = self.agent_mut(id).ok_or(text::UNKNOWN_AGENT)?;
        let text = std::mem::take(&mut agent.returned);
        Ok(Outcome::Unsent(Some(text).filter(|text| !text.is_empty())))
    }

    // Questions.

    pub fn ask(&mut self, id: AgentId, mut items: Vec<QuestionItem>) -> Result<QuestionId, String> {
        self.check_available(id)?;
        self.update_reporting();
        let next = QuestionId::after(self.last_question);
        let agent = self.agent_mut(id).ok_or(text::UNKNOWN_AGENT)?;
        if agent.reporting_to.is_some() {
            return Err(text::QUESTION_LEAD.to_owned());
        }
        if agent.question.is_some() {
            return Err(text::QUESTION_OPEN.to_owned());
        }
        if agent.turn != TurnState::Active {
            return Err(text::QUESTION_NO_TURN.to_owned());
        }
        let question = next.ok_or(text::QUESTION_IDS)?;
        for item in &mut items {
            item.text = agent.hide(&item.text);
            for option in &mut item.options {
                *option = agent.hide(option);
            }
        }
        agent.question = Some(Question {
            id: question,
            items,
        });
        self.last_question = Some(question);
        self.stop_for_question(id);
        Ok(question)
    }

    /// `None`: the user dismissed the question.
    pub fn answer(
        &mut self,
        id: AgentId,
        question: QuestionId,
        answers: Option<&[Answer]>,
    ) -> Done {
        let open = self
            .agent(id)
            .and_then(|agent| agent.question.as_ref())
            .filter(|open| open.id == question)
            .ok_or(text::QUESTION_GONE)?
            .clone();
        self.check_available(id)
            .map_err(|error| format!("{error}{AWAY_USER_HINT}"))?;
        let agent = self.agent(id).ok_or(text::UNKNOWN_AGENT)?;
        if agent.is_working() {
            return Err(text::ANSWER_BUSY.to_owned());
        }
        let prompt = match answers {
            Some(answers) => open
                .answer_prompt(answers)
                .map_err(|error| error.to_string())?,
            None => open.dismiss_prompt(DismissReason::User),
        };
        self.enqueue(id, prompt, Origin::Answer);
        self.start(id);
        self.send_next(id);
        Ok(Outcome::Done)
    }

    // Messages and edits of other agents.

    pub fn send_message(
        &mut self,
        sender: AgentId,
        recipient: AgentId,
        message: &str,
        reply_to: Option<MessageId>,
    ) -> Result<MessageId, String> {
        self.update_reporting();
        let from = self.agent(sender).ok_or(text::UNKNOWN_AGENT)?;
        let message = from.hide(message);
        let sender_name = from.name.clone();
        if recipient != sender && self.agent(recipient).is_some() {
            // The sender must choose another way, so its transcript shows only the call.
            self.check_available(recipient)?;
        }
        let checked = self.check_message(sender, recipient, reply_to);
        let id = checked.as_ref().ok().copied();
        let record = self.dispatched_row(sender, recipient, &message, reply_to, id);
        let id = checked?;
        self.last_message = Some(id);
        let to = self.agent_mut(recipient).ok_or(text::UNKNOWN_AGENT)?;
        to.messages.push_back(QueuedMessage {
            id,
            sender,
            sender_name,
            reply_to,
            text: message,
            record,
        });
        if to.question.is_none() {
            // It also starts an agent that failed before.
            self.start(recipient);
        }
        Ok(id)
    }

    fn check_message(
        &self,
        sender: AgentId,
        recipient: AgentId,
        reply_to: Option<MessageId>,
    ) -> Result<MessageId, String> {
        let from = self.agent(sender).ok_or(text::UNKNOWN_AGENT)?;
        let to = self.agent(recipient).ok_or(text::UNKNOWN_AGENT)?;
        let neighbours = from.reporting_to == Some(recipient)
            || to.reporting_to == Some(sender)
            || from.reporting_to.is_some() && from.reporting_to == to.reporting_to;
        let error = if sender == recipient {
            text::SEND_SELF
        } else if !neighbours {
            text::SEND_TREE
        } else if reply_to > self.last_message {
            text::SEND_REPLY
        } else if to.messages.len() >= MESSAGE_LIMIT {
            text::SEND_QUEUE
        } else {
            return MessageId::after(self.last_message).ok_or_else(|| text::SEND_IDS.to_owned());
        };
        Err(error.to_owned())
    }

    // Files.

    pub fn present_files(
        &mut self,
        id: AgentId,
        kind: PresentKind,
        files: Vec<PathBuf>,
    ) -> Result<(), String> {
        let agent = self.agent_mut(id).ok_or(text::UNKNOWN_AGENT)?;
        let at = time::now();
        for path in &files {
            agent.files.retain(|file| file.path != *path);
            agent.files.push(PresentedFile {
                path: path.clone(),
                at,
            });
        }
        let paths = files
            .iter()
            .map(|path| path.to_string_lossy().into_owned())
            .collect();
        let body = match kind {
            PresentKind::Attach => RecordBody::Attach { paths },
            PresentKind::Preview => RecordBody::Preview { paths },
        };
        agent.transcript.push(Some(at), body);
        if agent.turn.is_busy() && agent.turn != TurnState::Compacting {
            agent.current.has_reply = true;
        }
        Ok(())
    }

    pub fn detach_file(&mut self, id: AgentId, path: &Path) -> Done {
        let agent = self.agent_mut(id).ok_or(text::UNKNOWN_AGENT)?;
        let index = agent.files.iter().position(|file| file.path == path);
        agent.files.remove(index.ok_or(text::FILE_GONE)?);
        Ok(Outcome::Done)
    }

    /// The complete form for an edit that names only some values.
    pub fn merge_edit(&self, id: AgentId, edit: AgentEdit) -> Result<AgentForm, String> {
        let agent = self.agent(id).ok_or(text::UNKNOWN_AGENT)?;
        let config = merge_config(&agent.config, &edit)?;
        Ok(AgentForm {
            name: edit.name.unwrap_or_else(|| agent.name.clone()),
            config,
            avatar: agent.avatar,
            parent: agent.parent,
            compact_threshold: agent.compact_threshold,
            auto_claim_todos: agent.auto_claim_todos,
            initial_prompt: edit
                .initial_prompt
                .unwrap_or_else(|| agent.instructions_text()),
            skills: agent.skills.clone(),
        })
    }
}

impl Agent {
    /// The conversation must not change now.
    fn has_conversation_work(&self) -> bool {
        self.turn.is_busy() || self.question.is_some() || !self.waiting.is_empty()
    }

    fn set_instructions(&mut self, text: String) {
        if self.instructions_text() == text {
            return;
        }
        let revision = self
            .instructions
            .as_ref()
            .map_or(0, |instructions| instructions.revision);
        self.instructions = (!text.is_empty()).then(|| InitialPrompt {
            text,
            revision: revision + 1,
            applied: 0,
        });
    }

    fn instructions_text(&self) -> String {
        self.instructions
            .as_ref()
            .map_or_else(String::new, |prompt| prompt.text.clone())
    }
}

/// Pi has its provider in the model ID. The other harnesses have only one provider.
fn merge_config(old: &AgentConfig, edit: &AgentEdit) -> Result<AgentConfig, String> {
    let harness = edit.harness.unwrap_or(old.harness());
    let thinking = match &edit.thinking {
        Some(level) => level
            .parse::<Thinking>()
            .map_err(|error| error.to_string())?,
        None => old.thinking(),
    };
    let old_parts = old
        .model()
        .split_once(PI_MODEL_SEPARATOR)
        .filter(|_| old.harness() == Harness::Pi);
    let provider = edit.provider.as_deref();
    if provider.is_some_and(|provider| provider.contains(PI_MODEL_SEPARATOR)) {
        return Err(CONFIG_ERROR.to_owned());
    }
    let join = |provider: &str, model: &str| format!("{provider}{PI_MODEL_SEPARATOR}{model}");
    let model = if harness == Harness::Pi {
        let model = edit.model_id.as_deref();
        match (provider, model, old_parts) {
            (Some(provider), Some(model), _) => {
                match model.split_once(PI_MODEL_SEPARATOR) {
                    // The ID can have the same provider already.
                    Some((known, _)) if known == provider => model.to_owned(),
                    _ => join(provider, model),
                }
            }
            (Some(provider), None, Some((_, model))) => join(provider, model),
            (None, Some(model), Some((provider, _))) if !model.contains(PI_MODEL_SEPARATOR) => {
                join(provider, model)
            }
            (None, Some(model), _) => model.to_owned(),
            (Some(provider), None, None) => join(provider, old.model()),
            (None, None, _) => old.model().to_owned(),
        }
    } else {
        let model = edit.model_id.as_deref().unwrap_or(old.model());
        if provider.is_some_and(|provider| provider != harness.model_provider(model)) {
            return Err(CONFIG_ERROR.to_owned());
        }
        model.to_owned()
    };
    AgentConfig::new(harness, model, thinking).map_err(|error| error.to_string())
}
