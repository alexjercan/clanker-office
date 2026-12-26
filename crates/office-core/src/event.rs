//! What the agents of a floor do. The room shows these events.

use std::collections::VecDeque;

use crate::ids::{AgentId, MachineId, MailId, TicketId, TodoId};
use crate::ticket::TicketOrigin;

pub const EVENT_LIMIT: usize = 256;
/// The longest speech bubble, in UTF-8 bytes.
pub const SPEECH_MAX: usize = 160;
const ELLIPSIS: &str = "...";

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Activity {
    /// A call of a tool of the to-do machine. Refused calls make no event.
    Todo {
        tool: String,
    },
    SubmitWork {
        todo: TodoId,
        recipient: Option<AgentId>,
    },
    ApproveWork {
        todo: TodoId,
    },
    PeerMessage {
        recipient: AgentId,
        text: String,
    },
    Background {
        tool: String,
    },
    /// The agent shows files with `attach_files` or `preview_file`.
    PresentFiles {
        tool: String,
    },
    AskUser,
    /// A tool of the ticket machine or of an external machine.
    Machine {
        machine: MachineId,
        tool: String,
    },
    /// The agent got a ticket of the user.
    ReadTicket {
        ticket: TicketId,
    },
    /// The agent wrote to the user.
    SendMail {
        mail: MailId,
        subject: String,
    },
    /// A tool of the harness starts.
    WorkTool {
        name: String,
    },
    /// The last text of a completed turn. `direct` means that the user started the turn.
    Reply {
        text: String,
        direct: bool,
    },
    Away {
        text: String,
        substitute: Option<AgentId>,
    },
    /// The temporary lead of an away agent changed.
    LeadChanged {
        text: String,
        substitute: Option<AgentId>,
    },
    Returned {
        substitute: Option<AgentId>,
    },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AgentEvent {
    pub agent: AgentId,
    pub activity: Activity,
}

/// A new ticket on the floor.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TicketEvent {
    pub ticket: TicketId,
    pub origin: TicketOrigin,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct EventBatch {
    /// Oldest first.
    pub events: Vec<AgentEvent>,
    /// Oldest first.
    pub tickets: Vec<TicketEvent>,
    /// Events that were removed because nobody read them in time.
    pub lost: u64,
}

/// A queue that keeps the newest events.
#[derive(Clone, Debug, Default)]
pub struct EventQueue {
    events: VecDeque<AgentEvent>,
    tickets: VecDeque<TicketEvent>,
    lost: u64,
}

impl EventQueue {
    pub fn push(&mut self, agent: AgentId, activity: Activity) {
        if self.events.len() == EVENT_LIMIT {
            self.events.pop_front();
            self.lost += 1;
        }
        self.events.push_back(AgentEvent { agent, activity });
    }

    pub fn push_ticket(&mut self, ticket: TicketId, origin: TicketOrigin) {
        if self.tickets.len() == EVENT_LIMIT {
            self.tickets.pop_front();
            self.lost += 1;
        }
        self.tickets.push_back(TicketEvent { ticket, origin });
    }

    pub fn drain(&mut self) -> EventBatch {
        EventBatch {
            events: self.events.drain(..).collect(),
            tickets: self.tickets.drain(..).collect(),
            lost: std::mem::take(&mut self.lost),
        }
    }
}

/// The start of a Markdown text on one line, without the marks for bold text, code and headings.
pub fn speech(markdown: &str) -> String {
    let mut text = String::new();
    let mut line_start = true;
    let mut space = false;
    let mut rest = markdown;
    while let Some(c) = rest.chars().next() {
        if c <= ' ' {
            line_start |= c == '\n';
            space = !text.is_empty();
            rest = &rest[1..];
            continue;
        }
        if c == '`' {
            rest = &rest[1..];
            continue;
        }
        if let Some(after) = rest.strip_prefix("**") {
            rest = after;
            continue;
        }
        let heading = rest.trim_start_matches('#');
        if line_start && heading.len() < rest.len() && heading.starts_with(' ') {
            rest = heading;
            continue;
        }
        line_start = false;
        if text.len() + usize::from(space) + c.len_utf8() > SPEECH_MAX {
            let end = crate::text::prefix(&text, SPEECH_MAX - ELLIPSIS.len()).len();
            text.truncate(end);
            text.push_str(ELLIPSIS);
            return text;
        }
        if space {
            text.push(' ');
        }
        space = false;
        text.push(c);
        rest = &rest[c.len_utf8()..];
    }
    text
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_queue_keeps_the_newest_events() {
        let mut queue = EventQueue::default();
        for i in 0..EVENT_LIMIT + 3 {
            queue.push(
                AgentId::FIRST,
                Activity::WorkTool {
                    name: i.to_string(),
                },
            );
        }
        let batch = queue.drain();
        assert_eq!((batch.events.len(), batch.lost), (EVENT_LIMIT, 3));
        assert_eq!(
            batch.events[0].activity,
            Activity::WorkTool { name: "3".into() }
        );
        assert_eq!(queue.drain(), EventBatch::default());
        for number in 1..=EVENT_LIMIT as u32 + 1 {
            queue.push_ticket(TicketId::new(number).unwrap(), TicketOrigin::Browser);
        }
        let batch = queue.drain();
        assert_eq!((batch.tickets.len(), batch.lost), (EVENT_LIMIT, 1));
        assert_eq!(batch.tickets[0].ticket.get(), 2);
    }

    #[test]
    fn speech_is_one_plain_line() {
        assert_eq!(
            speech("## Done\n\nThe **fix** is in `main.c` #1"),
            "Done The fix is in main.c #1"
        );
        assert_eq!(speech("#tag 2 * 3"), "#tag 2 * 3");
        let long = speech(&"\u{e9}".repeat(100));
        assert!(long.ends_with("\u{e9}...") && long.len() <= SPEECH_MAX);
        assert_eq!(speech(&"a".repeat(SPEECH_MAX)).len(), SPEECH_MAX);
    }
}
