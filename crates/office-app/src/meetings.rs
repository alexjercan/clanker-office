//! The messages at the coffee table: a retro, a message for everybody, and the rounds that the Office starts
//! when a lead goes away or comes back. It asks the agents with ordinary prompts and reads their answers from
//! the conversations, also when nobody looks at the table.

use office_core::agent::{AgentSummary, Avatar, ProcessState};
use office_core::api::{Command, FloorApi, FloorView};
use office_core::event::{Activity, AgentEvent};
use office_core::ids::AgentId;
use office_core::transcript::{RecordBody, RecordId};
use office_sim::sim::Gathering;

use crate::ui::tooltip::state_text;

const REFRESH_SECONDS: f64 = 0.25;
/// Several leads can go away at the same time. They get one round.
const CHECK_IN_DELAY: f64 = 1.0;
const CHECK_IN_MAX_SECONDS: f64 = 15.0 * 60.0;
const CHECK_IN_QUESTION: &str = "A temporary lead is covering for an away employee. Give a brief status \
    update for the Office check-in. Include current work, blockers, and the next step. Reply here.";
const CHECK_IN_REPLIES: &str = "Office check-in replies for the temporary lead. Use these updates to \
    continue the team's work.";
const RETRO_QUESTION: &str = "Quick friendly team retro at the coffee table: what went well, what blocker \
    or friction did you hit, what fixed it, and what concrete note should we add to AGENTS.md or our \
    conventions and docs so we don't hit it again? Keep it short. Only answer here. Do not edit files or \
    message other agents for this: one of you gets all answers and combines them.";
/// The notes of the team follow. Only this agent edits the files, so two agents do not write the same lines.
const RETRO_COMBINE: &str = "You combine the notes of the team retro. Merge duplicates, keep only what is \
    true and useful, and skip what the files say already. Answer with one short numbered list of takeaways, \
    and name the file for each one: AGENTS.md, or the conventions or another doc of this project. Do not \
    edit files yet. The user reads your list and replies to you. Then make the changes that the user wants.\
    \n\nNotes of the team:";
const DOC_EXTENSION: &str = ".md";
const DOC_SEPARATOR: &str = " + ";
const DOT: &str = " \u{b7} ";
const USER: &str = "You";
const NOT_SENT: &str = "Not sent";
const DONE: &str = "Done";
const NOT_READ: &str = "Could not read the conversation";

fn handover_question(name: &str) -> String {
    format!(
        "You were the temporary lead for {name}. They have returned. Give them one short handover with \
         current work, blockers, and next steps. Reply here."
    )
}

/// A meeting has its own list of messages.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MeetingKind {
    Retro,
    AllHands,
}

impl MeetingKind {
    pub const fn label(self) -> &'static str {
        match self {
            Self::Retro => "Team Retro",
            Self::AllHands => "All-Hands",
        }
    }
}

/// When an agent gets a message.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Delivery {
    /// The user sent it, so it can interrupt a turn.
    Manual,
    /// It must arrive before this time.
    CheckInQuestion(f64),
    CheckInSummary,
    /// The employee that came back.
    Handover(AgentId),
}

/// A message to one agent with its answer, a message of the user, or a note of the Office.
#[derive(Clone, Debug)]
pub struct Message {
    /// `None` if it is not for one agent.
    pub agent: Option<(AgentId, Avatar)>,
    pub name: String,
    pub role: String,
    /// Empty for a message that has no state.
    pub state: String,
    /// The files that the takeaways name.
    pub docs: String,
    /// The answer, or what the user said.
    pub text: String,
    /// The takeaways of a retro.
    pub combines: bool,
    /// The message does not change after this.
    pub done: bool,
    /// The state has the reason.
    pub failed: bool,
    /// The width and the height of the text in the window, if they are known.
    pub size: Option<(i32, i32)>,
    prompt: String,
    /// The last record before the prompt.
    start: Option<RecordId>,
    revision: Option<u64>,
    /// An agent with an open question gets an automatic prompt later.
    sent: bool,
    arrival: Arrival,
    delivery: Delivery,
}

/// Where the prompt is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Arrival {
    Missing,
    Queued,
    Asked,
}

impl Message {
    fn note(name: &str, text: String) -> Self {
        Self {
            agent: None,
            name: name.to_owned(),
            role: String::new(),
            state: String::new(),
            docs: String::new(),
            text,
            combines: false,
            done: true,
            failed: false,
            size: None,
            prompt: String::new(),
            start: None,
            revision: None,
            sent: false,
            arrival: Arrival::Missing,
            delivery: Delivery::Manual,
        }
    }

    fn to(agent: &AgentSummary, prompt: String, combines: bool, delivery: Delivery) -> Self {
        let lead = if agent.acting_lead {
            format!("Temporary lead{DOT}")
        } else if agent.reporting_to.is_none() {
            format!("Boss{DOT}")
        } else {
            String::new()
        };
        let role = if combines {
            format!("{lead}Combined takeaways")
        } else {
            format!("{lead}Desk {}", agent.desk)
        };
        Self {
            agent: Some((agent.id, agent.avatar)),
            role,
            combines,
            done: false,
            prompt,
            delivery,
            ..Self::note(&agent.name, String::new())
        }
    }

    fn fail(&mut self, reason: impl Into<String>) {
        self.done = true;
        self.failed = true;
        self.size = None;
        self.state = reason.into();
    }

    fn send(&mut self, floor: &dyn FloorApi) {
        let Some((agent, _)) = self.agent else {
            return;
        };
        let Some(transcript) = floor.transcript(agent, None) else {
            return self.fail(NOT_READ);
        };
        self.start = transcript.records.last().map(|record| record.id);
        self.sent = true;
        let text = self.prompt.clone();
        match floor.execute(Command::Prompt { agent, text }) {
            Ok(_) => self.state = "Gets the message".into(),
            Err(error) => {
                let view = floor.view();
                let waits = view.agent(agent).is_some_and(|agent| agent.summary.waiting);
                self.fail(if waits {
                    "Did not get it. Answer its question first.".to_owned()
                } else {
                    error
                });
            }
        }
    }

    /// Take what the agent says after the prompt. The error is a text for the user.
    fn read(&mut self, floor: &dyn FloorApi, agent: AgentId) -> Result<(), &'static str> {
        let Some(transcript) = floor.transcript(agent, self.revision) else {
            // Without a known revision there is always a transcript of a known agent.
            return if self.revision.is_some() {
                Ok(())
            } else {
                Err(NOT_READ)
            };
        };
        self.revision = Some(transcript.revision);
        let records = &transcript.records;
        let is_start = |start| records.iter().any(|record| record.id == start);
        if self.start.is_some_and(|start| !is_start(start)) {
            return Err("The conversation was cleared");
        }
        let mut arrival = Arrival::Missing;
        let mut reply = String::new();
        for record in records.iter().filter(|record| Some(record.id) > self.start) {
            match &record.body {
                RecordBody::User { text } if text.trim() == self.prompt.trim() => {
                    arrival = Arrival::Asked;
                    reply.clear();
                }
                RecordBody::Queued { text } if text.trim() == self.prompt.trim() => {
                    arrival = Arrival::Queued;
                }
                RecordBody::Assistant { text } if arrival == Arrival::Asked => {
                    let text = text.trim();
                    if !text.is_empty() && !reply.is_empty() {
                        reply.push_str("\n\n");
                    }
                    reply.push_str(text);
                }
                _ => {}
            }
        }
        if self.arrival == Arrival::Asked && arrival != Arrival::Asked {
            return Err("The conversation was cleared");
        }
        self.arrival = arrival;
        if self.text != reply {
            self.text = reply;
            self.size = None;
        }
        Ok(())
    }

    fn refresh(&mut self, floor: &dyn FloorApi, elapsed: f64) {
        let Some((id, _)) = self.agent else {
            return;
        };
        // Read the conversation before the state. If it does not change in between, they fit together.
        let read = if self.sent {
            self.read(floor, id)
        } else {
            Ok(())
        };
        let view = floor.view();
        let Some(agent) = view.agent(id).map(|agent| &agent.summary) else {
            return self.fail("Does not work here anymore");
        };
        if let Some(away) = &agent.away {
            return self.fail(format!("Away: {}", away.reason_text()));
        }
        if let Delivery::Handover(returned) = self.delivery
            && available(&view, returned).is_none()
        {
            return self.fail("Returning employee unavailable");
        }
        if matches!(self.delivery, Delivery::CheckInQuestion(until) if elapsed >= until) {
            return self.fail("Check-in expired");
        }
        let is_busy = agent.turn.is_busy();
        let is_starting = agent.process == ProcessState::Starting;
        if !self.sent {
            if self.delivery == Delivery::CheckInSummary && !agent.acting_lead {
                return self.fail("No longer a temporary lead");
            }
            self.state = state_text(agent).into();
            let is_free = self.delivery == Delivery::Manual || (!is_busy && !is_starting);
            if !agent.waiting && is_free {
                self.send(floor);
            }
            return;
        }
        if let Err(error) = read {
            return self.fail(error);
        }
        if agent.process == ProcessState::Failed {
            return self.fail(format!("{}: {}", state_text(agent), agent.status));
        }
        let rests = !is_busy && !agent.waiting && !is_starting;
        let is_same = floor.transcript(id, self.revision).is_none();
        if rests && is_same && self.arrival == Arrival::Missing {
            // For example, the user stopped the turn before the prompt could start.
            return self.fail("Did not get the message");
        }
        self.done = rests && is_same && self.arrival == Arrival::Asked;
        let speaks = is_busy && !agent.waiting && !self.text.is_empty();
        self.state = match (self.done, speaks) {
            (true, _) => DONE,
            (false, true) => "Speaking...",
            (false, false) => state_text(agent),
        }
        .into();
        if self.done && self.combines {
            self.docs = docs(&self.text);
            self.size = None;
        }
    }
}

/// The Markdown files that a text names, each one once.
fn docs(text: &str) -> String {
    let is_path = |c: char| c.is_ascii_alphanumeric() || "_-./".contains(c);
    let mut docs: Vec<&str> = Vec::new();
    for path in text.split(|c| !is_path(c)) {
        // The end of a sentence.
        let path = path.trim_end_matches('.');
        let is_doc = path.ends_with(DOC_EXTENSION) && path != DOC_EXTENSION;
        if is_doc && !docs.contains(&path) {
            docs.push(path);
        }
    }
    docs.join(DOC_SEPARATOR)
}

fn available(view: &FloorView, id: AgentId) -> Option<&AgentSummary> {
    let agent = &view.agent(id)?.summary;
    agent.away.is_none().then_some(agent)
}

/// The agents that are not away, by desk.
fn team(view: &FloorView) -> Vec<&AgentSummary> {
    let agents = view.agents.iter().map(|agent| &agent.summary);
    let mut agents: Vec<_> = agents.filter(|agent| agent.away.is_none()).collect();
    agents.sort_by_key(|agent| agent.desk);
    agents
}

pub type Messages = Vec<Message>;

/// The former temporary lead writes to the employee that came back.
#[derive(Clone, Copy, Debug)]
struct Handover {
    returned: AgentId,
    /// The index of the question in the messages of the all-hands.
    question: usize,
}

/// How many agents a message did not reach.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Sent {
    pub asked: usize,
    pub missed: usize,
}

/// All messages of one floor.
#[derive(Debug)]
pub struct Meetings {
    retro: Messages,
    all_hands: Messages,
    /// The last meeting.
    last: MeetingKind,
    /// The takeaways come after the answers of the retro.
    collects: bool,
    call: Option<Gathering>,
    refresh_at: f64,
    /// Wait for more leads that go away.
    check_in_at: Option<f64>,
    pending_away: Vec<AgentId>,
    /// The questions of the running round, and who gets the answers.
    check_in: Option<(std::ops::Range<usize>, Vec<AgentId>)>,
    handovers: Vec<Handover>,
}

impl Default for Meetings {
    fn default() -> Self {
        Self {
            retro: Vec::new(),
            all_hands: Vec::new(),
            last: MeetingKind::Retro,
            collects: false,
            call: None,
            refresh_at: 0.0,
            check_in_at: None,
            pending_away: Vec::new(),
            check_in: None,
            handovers: Vec::new(),
        }
    }
}

impl Meetings {
    pub fn messages(&self, kind: MeetingKind) -> &Messages {
        match kind {
            MeetingKind::Retro => &self.retro,
            MeetingKind::AllHands => &self.all_hands,
        }
    }

    pub fn messages_mut(&mut self, kind: MeetingKind) -> &mut Messages {
        match kind {
            MeetingKind::Retro => &mut self.retro,
            MeetingKind::AllHands => &mut self.all_hands,
        }
    }

    /// The takeaways of the last retro.
    pub fn takeaways(&self) -> Option<&Message> {
        self.retro.iter().find(|message| message.combines)
    }

    /// A second click must not send the retro again while the team answers.
    pub fn retro_runs(&self) -> bool {
        self.collects || self.retro.iter().any(|message| !message.done)
    }

    /// Who must walk to the table now.
    pub fn take_call(&mut self) -> Option<Gathering> {
        self.call.take()
    }

    pub fn call_break(&mut self) {
        self.call = Some(Gathering::Break);
    }

    /// How many agents answered the last message of the user.
    pub fn status(&self) -> Option<String> {
        let messages = self.messages(self.last);
        let last = messages.iter().rposition(|message| message.agent.is_none());
        let newest = &messages[last.map_or(0, |last| last + 1)..];
        let asked: Vec<_> = newest.iter().filter(|message| !message.combines).collect();
        if asked.is_empty() {
            return None;
        }
        let failed = asked.iter().filter(|message| message.failed).count();
        let answered = asked.iter().filter(|message| message.done).count() - failed;
        let problem = match failed {
            0 => String::new(),
            _ => format!(", {failed} failed"),
        };
        Some(format!(
            "{}: {answered} of {} answered{problem}",
            self.last.label(),
            asked.len()
        ))
    }

    /// An agent answers only its newest message. The older one keeps the text that it has.
    fn close_messages(&mut self, floor: &dyn FloorApi, agent: AgentId, elapsed: f64) {
        for message in self.retro.iter_mut().chain(&mut self.all_hands) {
            let is_later = !message.sent
                && matches!(
                    message.delivery,
                    Delivery::CheckInSummary | Delivery::Handover(_)
                );
            let is_for = message.agent.is_some_and(|(id, _)| id == agent);
            if !is_for || message.done || is_later {
                continue;
            }
            if message.sent {
                message.refresh(floor, elapsed);
            }
            if !message.done {
                message.done = true;
                message.state = "Got a newer message".into();
            }
        }
    }

    /// Send a prompt of the user to everybody.
    fn ask_everybody(
        &mut self,
        floor: &dyn FloorApi,
        kind: MeetingKind,
        prompt: &str,
        elapsed: f64,
    ) -> Sent {
        self.last = kind;
        self.call = Some(Gathering::Meeting);
        let mut sent = Sent {
            asked: 0,
            missed: 0,
        };
        for agent in team(&floor.view()) {
            self.close_messages(floor, agent.id, elapsed);
            let mut message = Message::to(agent, prompt.to_owned(), false, Delivery::Manual);
            message.send(floor);
            sent.asked += 1;
            sent.missed += usize::from(message.failed);
            self.messages_mut(kind).push(message);
        }
        sent
    }

    /// Forget the last retro, and ask everybody.
    pub fn start_retro(&mut self, floor: &dyn FloorApi, elapsed: f64) -> Sent {
        self.retro.clear();
        let sent = self.ask_everybody(floor, MeetingKind::Retro, RETRO_QUESTION, elapsed);
        self.collects = sent.missed < sent.asked;
        sent
    }

    fn say(&mut self, kind: MeetingKind, role: String, text: &str) -> usize {
        let messages = self.messages_mut(kind);
        messages.push(Message {
            role,
            ..Message::note(USER, text.to_owned())
        });
        messages.len() - 1
    }

    fn mark_unsent(&mut self, kind: MeetingKind, index: usize) {
        let message = &mut self.messages_mut(kind)[index];
        message.failed = true;
        message.state = NOT_SENT.into();
    }

    /// The user says something to everybody.
    pub fn tell_everybody(&mut self, floor: &dyn FloorApi, text: &str, elapsed: f64) -> Sent {
        let kind = MeetingKind::AllHands;
        let index = self.say(kind, "To everybody".into(), text);
        let sent = self.ask_everybody(floor, kind, text, elapsed);
        if sent.missed == sent.asked {
            self.mark_unsent(kind, index);
        }
        sent
    }

    /// The user replies to the takeaways. The error is a text for the user.
    pub fn reply(&mut self, floor: &dyn FloorApi, text: &str, elapsed: f64) -> Result<(), String> {
        let kind = MeetingKind::Retro;
        let takeaways = self.takeaways();
        let Some((name, (lead, _))) =
            takeaways.and_then(|message| Some((message.name.clone(), message.agent?)))
        else {
            debug_assert!(false, "the field is open only with takeaways");
            return Ok(());
        };
        let index = self.say(kind, format!("To {name}"), text);
        let view = floor.view();
        let error = if view.agent(lead).is_none() {
            Some(format!("{name} does not work here anymore."))
        } else if let Some(agent) = available(&view, lead) {
            self.close_messages(floor, lead, elapsed);
            let mut message = Message::to(agent, text.to_owned(), false, Delivery::Manual);
            message.send(floor);
            let failed = message.failed;
            self.retro.push(message);
            failed.then(|| format!("{} did not get the message.", agent.name))
        } else {
            Some(format!("{name} did not get the message."))
        };
        match error {
            Some(error) => {
                self.mark_unsent(kind, index);
                Err(error)
            }
            None => Ok(()),
        }
    }

    /// A boss of others is the best choice, and then an agent without a boss.
    fn choose_lead<'a>(&self, view: &'a FloorView) -> Option<&'a AgentSummary> {
        let mut best = None;
        for message in &self.retro {
            let agent = message.agent.and_then(|(id, _)| available(view, id));
            let Some(agent) = agent.filter(|agent| agent.process != ProcessState::Failed) else {
                continue;
            };
            let team = team(view);
            let leads = team
                .iter()
                .any(|other| other.reporting_to == Some(agent.id));
            let score = 2 * u8::from(agent.reporting_to.is_none()) + u8::from(leads);
            if best.is_none_or(|(best, _)| score > best) {
                best = Some((score, agent));
            }
        }
        best.map(|(_, agent)| agent)
    }

    /// The answers of the agents that still work here.
    fn notes(messages: &[Message], view: &FloorView) -> String {
        let mut notes = String::new();
        for message in messages {
            let agent = message.agent.and_then(|(id, _)| available(view, id));
            if agent.is_some() && !message.text.is_empty() {
                notes.push_str(&format!("\n\n{}: {}", message.name, message.text));
            }
        }
        notes
    }

    /// The second half of the retro: one agent gets all answers.
    fn combine(&mut self, floor: &dyn FloorApi, elapsed: f64) {
        self.collects = false;
        let view = floor.view();
        let notes = Self::notes(&self.retro, &view);
        let Some(lead) = self.choose_lead(&view).filter(|_| !notes.is_empty()) else {
            return;
        };
        self.close_messages(floor, lead.id, elapsed);
        let prompt = format!("{RETRO_COMBINE}{notes}");
        let mut message = Message::to(lead, prompt, true, Delivery::Manual);
        message.refresh(floor, elapsed);
        self.retro.push(message);
    }

    /// Start a round of the Office if a lead goes away or comes back.
    pub fn event(&mut self, event: &AgentEvent, view: &FloorView, elapsed: f64) {
        match &event.activity {
            Activity::Away { .. } | Activity::LeadChanged { .. } => {
                if view.agent(event.agent).is_some() && !self.pending_away.contains(&event.agent) {
                    self.pending_away.push(event.agent);
                }
                self.check_in_at = Some(elapsed + CHECK_IN_DELAY);
            }
            Activity::Returned { substitute } => {
                let former = substitute.and_then(|id| available(view, id));
                let returned = available(view, event.agent);
                if let (Some(former), Some(returned)) = (former, returned) {
                    self.begin_handover(former, returned);
                }
            }
            _ => {}
        }
    }

    fn begin_handover(&mut self, former: &AgentSummary, returned: &AgentSummary) {
        let text = format!("{} has returned.", returned.name);
        self.all_hands.push(Message::note("Return handover", text));
        let handover = Handover {
            returned: returned.id,
            question: self.all_hands.len(),
        };
        self.all_hands.push(Message::to(
            former,
            handover_question(&returned.name),
            false,
            Delivery::Handover(returned.id),
        ));
        self.handovers.retain(|old| old.returned != returned.id);
        self.handovers.push(handover);
    }

    /// One round gives all newly chosen temporary leads the same short update.
    fn begin_check_in(&mut self, floor: &dyn FloorApi, elapsed: f64) {
        self.check_in_at = None;
        let view = floor.view();
        let mut leads = Vec::new();
        for id in std::mem::take(&mut self.pending_away) {
            let away = view.agent(id).and_then(|agent| agent.summary.away.as_ref());
            let lead = away.and_then(|away| view.agent(away.substitute?));
            let lead = lead.map(|agent| &agent.summary);
            if let Some(lead) = lead.filter(|agent| agent.acting_lead)
                && !leads.contains(&lead.id)
            {
                leads.push(lead.id);
            }
        }
        if leads.is_empty() {
            return;
        }
        let text = "A short status update for the temporary leads.";
        let note = Message::note("Temporary lead check-in", text.into());
        self.all_hands.push(note);
        let first = self.all_hands.len();
        let delivery = Delivery::CheckInQuestion(elapsed + CHECK_IN_MAX_SECONDS);
        for agent in team(&view) {
            let message = Message::to(agent, CHECK_IN_QUESTION.into(), false, delivery);
            self.all_hands.push(message);
        }
        self.check_in = Some((first..self.all_hands.len(), leads));
        self.last = MeetingKind::AllHands;
        self.call = Some(Gathering::Meeting);
    }

    fn finish_check_in(&mut self, floor: &dyn FloorApi) {
        let is_done = |message: &Message| message.done;
        let Some((round, leads)) = self
            .check_in
            .take_if(|(round, _)| self.all_hands[round.clone()].iter().all(is_done))
        else {
            return;
        };
        let view = floor.view();
        let answers = self.all_hands[round].iter();
        let answers: Messages = answers.filter(|message| !message.failed).cloned().collect();
        let prompt = format!("{CHECK_IN_REPLIES}{}", Self::notes(&answers, &view));
        for lead in leads {
            if let Some(lead) = available(&view, lead).filter(|agent| agent.acting_lead) {
                let delivery = Delivery::CheckInSummary;
                let message = Message::to(lead, prompt.clone(), false, delivery);
                self.all_hands.push(message);
            }
        }
    }

    fn finish_handovers(&mut self, floor: &dyn FloorApi) {
        if self.handovers.is_empty() {
            return;
        }
        let view = floor.view();
        for handover in std::mem::take(&mut self.handovers) {
            let Some(returned) = available(&view, handover.returned) else {
                continue;
            };
            let reply = &self.all_hands[handover.question];
            if !reply.done {
                self.handovers.push(handover);
            } else if !reply.failed && !reply.text.is_empty() {
                let prompt = format!("Office handover from {}:\n\n{}", reply.name, reply.text);
                let delivery = Delivery::Handover(returned.id);
                let message = Message::to(returned, prompt, false, delivery);
                self.all_hands.push(message);
            }
        }
    }

    /// Read the answers, and send the next messages. Call it in each frame.
    pub fn tick(&mut self, floor: &dyn FloorApi, elapsed: f64) {
        if elapsed < self.refresh_at {
            return;
        }
        self.refresh_at = elapsed + REFRESH_SECONDS;
        for message in self.retro.iter_mut().chain(&mut self.all_hands) {
            if !message.done {
                message.refresh(floor, elapsed);
            }
        }
        if self.collects && self.retro.iter().all(|message| message.done) {
            self.combine(floor, elapsed);
        }
        self.finish_check_in(floor);
        if self.check_in.is_none()
            && self.check_in_at.is_some_and(|at| elapsed >= at)
            && !floor.view().availability_checks
        {
            self.begin_check_in(floor, elapsed);
        }
        self.finish_handovers(floor);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn takeaways_name_each_file_once() {
        let text = "1. AGENTS.md: Say it. 2. See docs/style.md. 3. AGENTS.md, not a.mdx or .md";
        assert_eq!(docs(text), "AGENTS.md + docs/style.md");
        assert_eq!(docs("No files."), "");
    }
}
