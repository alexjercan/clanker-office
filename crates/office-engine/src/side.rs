//! Side questions: a temporary copy of the conversation answers, and the agent does not see it.

use office_core::api::Outcome;
use office_core::harness::Harness;
use office_core::ids::AgentId;
use office_core::session::SessionId;
use office_core::time;
use office_core::transcript::{Record, RecordBody, RecordId, ToolState, Transcript};
use office_harnesses::protocol::OpenSession;
use tokio::sync::oneshot;

use crate::agent::{Agent, SideQuestion};
use crate::state::{Effect, SideRequest, State};
use crate::text;

/// Side questions of one floor at the same time.
const SIDE_LIMIT: usize = 4;
/// The part of a conversation for a harness that cannot copy its session.
const TRANSCRIPT_LIMIT: usize = 96 * 1024;

impl State {
    pub fn check_side(&self, id: AgentId, question: &str) -> Result<Harness, String> {
        self.check_available(id)?;
        if question.trim().is_empty() {
            return Err(text::BTW_EMPTY.to_owned());
        }
        let agent = self.agent(id).ok_or(text::UNKNOWN_AGENT)?;
        if agent.transcript.records().is_empty() {
            return Err(text::NO_CONVERSATION.to_owned());
        }
        Ok(agent.config.harness())
    }

    pub fn ask_side(&mut self, id: AgentId, question: &str) -> Result<Outcome, String> {
        let harness = self.check_side(id, question)?;
        let running: usize = self.agents().map(|agent| agent.side_questions.len()).sum();
        let agent = self.agent_mut(id).ok_or(text::UNKNOWN_AGENT)?;
        let source = if harness.can_fork() {
            let session = agent
                .session
                .as_ref()
                .filter(|session| session.used && session.id.is_valid_for(harness))
                .ok_or(text::BTW_NO_SESSION)?;
            Some(session.id.clone())
        } else {
            None
        };
        if running >= SIDE_LIMIT {
            return Err(text::BTW_LIMIT.to_owned());
        }
        let copy = SessionId::random().map_err(|_| text::NO_SESSION_ID)?;
        let prompt = agent.side_prompt(question, source.is_none());
        let question = agent.hide(question);
        let record = agent.transcript.push(
            Some(time::now()),
            RecordBody::Btw {
                question,
                answer: None,
                state: ToolState::Running,
            },
        );
        let (cancel, cancelled) = oneshot::channel();
        agent.side_questions.push(SideQuestion {
            record,
            _cancel: cancel,
        });
        let request = SideRequest {
            agent: id,
            record,
            config: agent.config.clone(),
            open: OpenSession::Fork { source, copy },
            text: prompt,
            cancelled,
        };
        self.effects.push(Effect::Side(request));
        Ok(Outcome::Done)
    }

    pub fn side_answered(&mut self, id: AgentId, record: RecordId, result: Result<String, String>) {
        let Some(agent) = self.agent_mut(id) else {
            return;
        };
        let count = agent.side_questions.len();
        agent.side_questions.retain(|side| side.record != record);
        if agent.side_questions.len() == count {
            // The conversation was cleared.
            return;
        }
        let (new_state, new_answer) = match result {
            Ok(answer) => (ToolState::Done, answer),
            Err(error) => (ToolState::Failed, error),
        };
        let new_answer = agent.hide(&new_answer);
        agent.transcript.update(record, |body| {
            if let RecordBody::Btw { answer, state, .. } = body {
                *answer = Some(new_answer);
                *state = new_state;
            }
        });
    }
}

impl Agent {
    fn side_prompt(&self, question: &str, with_transcript: bool) -> String {
        let mut prompt = text::BTW_HEADER.to_owned();
        if self.turn.is_busy() {
            prompt.push_str(text::BTW_WORKING);
        }
        if with_transcript {
            let (history, cut) = history(&self.transcript);
            prompt.push_str(text::BTW_TRANSCRIPT);
            if cut {
                prompt.push_str(text::BTW_TRANSCRIPT_CUT);
            }
            prompt.push_str(&history);
            prompt.push_str(text::BTW_TRANSCRIPT_END);
        }
        prompt.push_str(question);
        prompt
    }
}

/// The last complete records that fit, and if older records are missing.
fn history(transcript: &Transcript) -> (String, bool) {
    let mut parts = Vec::new();
    let mut size = 0;
    let mut cut = false;
    for record in transcript.records().iter().rev() {
        let Some(line) = history_line(record) else {
            continue;
        };
        size += line.len() + 1;
        if size > TRANSCRIPT_LIMIT {
            cut = true;
            if parts.is_empty() {
                // One record is larger than the limit. Its end is the newest part.
                let mut start = line.len() - TRANSCRIPT_LIMIT.min(line.len());
                while !line.is_char_boundary(start) {
                    start += 1;
                }
                parts.push(line[start..].to_owned());
            }
            break;
        }
        parts.push(line);
    }
    parts.reverse();
    (parts.join("\n"), cut)
}

fn history_line(record: &Record) -> Option<String> {
    Some(match &record.body {
        RecordBody::User { text } => format!("You: {text}"),
        RecordBody::Assistant { text } => format!("Agent: {text}"),
        RecordBody::PeerOut(peer) => format!("Peer out: {}: {}", peer.recipient, peer.text),
        RecordBody::PeerIn(peer) => format!("Peer in: {}: {}", peer.sender, peer.text),
        RecordBody::Tool(call) if call.preview.is_empty() => {
            format!("Tool: {} ({})", call.name, call.state.label())
        }
        RecordBody::Tool(call) => {
            format!(
                "Tool: {}: {} ({})",
                call.name,
                call.preview,
                call.state.label()
            )
        }
        RecordBody::Background { title, detail, .. } => format!("Tool: {title}: {detail}"),
        RecordBody::Attach { paths, .. } | RecordBody::Preview { paths, .. } => {
            format!("Tool: files: {}", paths.join(", "))
        }
        RecordBody::Queued { .. } | RecordBody::Btw { .. } => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_history_has_the_newest_complete_records() {
        let mut transcript = Transcript::default();
        for index in 0..100 {
            let text = format!("{index} {}", "x".repeat(2000));
            transcript.push(None, RecordBody::User { text });
        }
        transcript.push(
            None,
            RecordBody::Btw {
                question: "hidden".into(),
                answer: None,
                state: ToolState::Running,
            },
        );
        let (text, cut) = history(&transcript);
        assert!(cut && text.len() <= TRANSCRIPT_LIMIT && text.starts_with("You: "));
        assert!(text.contains("You: 99 ") && !text.contains("hidden") && !text.contains("You: 1 "));
        let mut large = Transcript::default();
        large.push(
            None,
            RecordBody::Assistant {
                text: "\u{e9}".repeat(TRANSCRIPT_LIMIT),
            },
        );
        let (text, cut) = history(&large);
        assert!(cut && text.len() <= TRANSCRIPT_LIMIT && text.len() > TRANSCRIPT_LIMIT - 4);
    }
}
