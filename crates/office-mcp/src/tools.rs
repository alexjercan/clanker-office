//! The tools that belong to no machine, and the instructions for the model.

use std::sync::Arc;

use office_core::event::Activity;
use office_core::harness::Harness;
use office_core::host::{AgentEdit, FloorHost};
use office_core::ids::{AgentId, MessageId};
use office_machines::arguments::{Arguments, need};
use office_machines::builtin::run_blocking;
use office_machines::tool::{HARNESSES, Hint, Kind, Reply, Tool, ToolSpec, optional, required};
use office_machines::{Call, Machines};
use serde_json::{Value, json};

pub const LIST_AGENTS: &str = "list_agents";
pub const LIST_SKILLS: &str = "list_skills";
pub const SEND_MESSAGE: &str = "send_message";
pub const EDIT_AGENT: &str = "edit_agent";
pub const ASK_USER: &str = "ask_user";

/// The arguments of `SEND_MESSAGE`. The harnesses also report them.
pub mod key {
    pub const AGENT: &str = "agent_id";
    pub const MESSAGE: &str = "message";
    pub const REPLY_TO: &str = "reply_to";
}
use key::{AGENT, MESSAGE, REPLY_TO};

const NAME: &str = "name";
const HARNESS: &str = "harness";
const PROVIDER: &str = "provider";
const MODEL: &str = "model_id";
const THINKING: &str = "thinking";
const INITIAL_PROMPT: &str = "initial_prompt";
const QUESTIONS: &str = "questions";
const STATE: &str = "state";

const AGENT_RULE: &str = "use the ID of an agent";
const MESSAGE_RULE: &str = "use the ID of a message";
/// The answer to each tool that changes something while the agent waits for the user.
pub const WAITING: &str = "Waiting";

/// The model reads this text one time, at the start of a session.
pub const INSTRUCTIONS: &str = "Clanker provides shared project to-dos, parallel delegation, and per-agent background jobs.\n\n\
Call list_skills to read playbooks attached to your agent.\n\n\
For multi-step work, call todo_list first and reuse a matching task or create one. \
Record blockers and mark work completed only after verification. Skip the tree for trivial requests.\n\n\
The user writes tickets for this project. Clanker gives each new ticket to one agent, and that agent turns it into to-dos. \
Use ticket_list and ticket_get to read them. Use ticket_plan or ticket_decline only for a ticket that Clanker gave to you.\n\n\
Write to the user with mail_send. A mail does not block you: end the turn or do other work, and the answer comes to you later. \
Use needs_answer for a question. Use ask_user only if nothing else can be done until the user answers, because it blocks you. \
Clanker asks for a report as a mail when a ticket or a to-do with subtasks is done. Do not send a report before that.\n\n\
The printer keeps a read-only copy of each file that agents present and that the user adds. \
Use printer_list and printer_get to find a file and its path.\n\n\
If the work of a to-do is big, or if others change the project at the same time, call work_start for a separate copy of the project. \
Commit there and hand the work in with work_submit. Never bring it into the project yourself: the team lead or the user approves it. \
A to-do with work can be completed only by an approval.\n\n\
Parallelize independent work when it will save time. Use list_agents to find available agents. \
Give each agent a separate subtask with a clear scope and send its to-do ID with send_message. Avoid overlapping edits. \
Keep working or end the turn without polling for replies; integrate and verify the results when they arrive.\n\n\
Use background_start for long builds, test suites, and CI watches when you can continue working or end the turn. \
Clanker wakes the owning agent when the job finishes. Use background_output to check its outcome before reporting success.\n\n\
If list_agents shows a parent_id for your agent, send questions to that parent \
with send_message, then end the turn. Only agents without a parent_id can use ask_user.\n\n\
You work in an office. The user sees each agent as an employee in one room, and only the user hires and fires. \
Do not start subagents, also not with the tools of your own harness. Give work to the employees that exist.\n\n\
You can use send_message only with your parent, your children, and agents that have the same parent_id as you. \
Pass other requests through your parent.";

const FIRST_TOOLS: &[ToolSpec] = &[
    ToolSpec {
        name: LIST_AGENTS,
        description: "List Clanker agents, including your own ID.",
        fields: &[],
        hint: Hint::ReadOnly,
    },
    ToolSpec {
        name: LIST_SKILLS,
        description: "List your agent's attached skills and read their playbooks.",
        fields: &[],
        hint: Hint::ReadOnly,
    },
    ToolSpec {
        name: SEND_MESSAGE,
        description: "Queue a message to another Clanker agent. \
            When delegating, send the shared to-do ID and scope. Read assigned work with todo_get. \
            Use the received message ID as reply_to to link a reply. Does not wait for a reply.",
        fields: &[
            required(AGENT, Kind::Id),
            required(MESSAGE, Kind::Text),
            optional(REPLY_TO, Kind::Id),
        ],
        hint: Hint::None,
    },
    ToolSpec {
        name: EDIT_AGENT,
        description: "Edit a Clanker agent. Omitted settings stay unchanged. \
            An empty initial_prompt clears the saved instructions. \
            Model and thinking changes reopen the existing conversation. Changing harness clears the conversation and starts a fresh session. \
            A restart requires an idle agent and discards queued messages.",
        fields: &[
            required(AGENT, Kind::Id),
            optional(NAME, Kind::Text),
            optional(HARNESS, Kind::Harness),
            optional(PROVIDER, Kind::Text),
            optional(MODEL, Kind::Text),
            optional(THINKING, Kind::Text),
            optional(INITIAL_PROMPT, Kind::String),
        ],
        hint: Hint::None,
    },
];

const LAST_TOOLS: &[ToolSpec] = &[ToolSpec {
    name: ASK_USER,
    description: "Ask the user in Clanker. Ends your turn until the user answers, and you can do nothing else until then. \
        If you can do other work, use mail_send with needs_answer. \
        Keep each option short: the chat shows at most three rows of it. \
        If list_agents shows a parent_id for your agent, send questions to that parent \
        with send_message, then end the turn. Only agents without a parent_id can use ask_user.",
    fields: &[required(QUESTIONS, Kind::Questions)],
    hint: Hint::None,
}];

fn own_tools() -> impl Iterator<Item = &'static ToolSpec> {
    FIRST_TOOLS.iter().chain(LAST_TOOLS)
}

/// All tools of a floor. The tools of the machines of the project come last.
pub fn list(machines: &Machines) -> Vec<Tool> {
    FIRST_TOOLS
        .iter()
        .map(Tool::from)
        .chain(machines.fixed_tools())
        .chain(LAST_TOOLS.iter().map(Tool::from))
        .chain(machines.external_tools())
        .collect()
}

/// Run a tool. `None`: the floor has no such tool.
pub async fn call(machines: &Machines, call: Call) -> Option<Reply> {
    let blocked = |read_only: bool| !read_only && call.host.is_waiting(call.agent);
    if let Some(spec) = own_tools().find(|spec| spec.name == call.tool) {
        if blocked(spec.hint == Hint::ReadOnly) {
            return Some(Reply::error(WAITING));
        }
        return Some(run_blocking(call, |call| run(call).into()).await);
    }
    let machine = machines.find(&call.tool)?;
    let read_only = machine
        .tools()
        .iter()
        .any(|tool| tool.name == call.tool && tool.read_only);
    if blocked(read_only) {
        return Some(Reply::error(WAITING));
    }
    Some(machine.call(call).await)
}

fn run(call: Call) -> Result<Value, String> {
    let Call {
        host,
        agent,
        tool,
        arguments,
    } = call;
    let arguments = Arguments::new(arguments);
    match tool.as_str() {
        LIST_AGENTS => {
            arguments.finish(&[])?;
            Ok(json!({"self_id": agent, "agents": host.agents()}))
        }
        LIST_SKILLS => {
            arguments.finish(&[])?;
            let skills: Vec<Value> = host
                .skills(agent)?
                .iter()
                .map(|skill| {
                    json!({
                        "id": skill.id,
                        "name": skill.id,
                        "description": skill.description,
                        "playbook": skill.text,
                    })
                })
                .collect();
            Ok(json!({"skills": skills}))
        }
        SEND_MESSAGE => send_message(&host, agent, arguments),
        EDIT_AGENT => edit_agent(&host, agent, arguments),
        _ => ask_user(&host, agent, arguments),
    }
}

fn agent_id(arguments: &mut Arguments) -> Result<AgentId, String> {
    need(arguments.id(AGENT, AGENT_RULE, AgentId::new)?, AGENT)
}

fn send_message(
    host: &Arc<dyn FloorHost>,
    agent: AgentId,
    mut arguments: Arguments,
) -> Result<Value, String> {
    let text = need(arguments.text(MESSAGE)?, MESSAGE)?;
    let recipient = agent_id(&mut arguments)?;
    let reply_to = arguments.id(REPLY_TO, MESSAGE_RULE, MessageId::new)?;
    arguments.finish(&[AGENT, MESSAGE, REPLY_TO])?;
    let message = host.send_message(agent, recipient, text.clone(), reply_to)?;
    host.activity(agent, Activity::PeerMessage { recipient, text });
    Ok(json!({"message_id": message, STATE: "queued"}))
}

fn edit_agent(
    host: &Arc<dyn FloorHost>,
    agent: AgentId,
    mut arguments: Arguments,
) -> Result<Value, String> {
    let initial_prompt = arguments.string(INITIAL_PROMPT)?;
    let target = agent_id(&mut arguments)?;
    let name = arguments.text(NAME)?;
    let harness = arguments
        .text(HARNESS)?
        .map(|text| {
            HARNESSES
                .into_iter()
                .find(|harness| harness.id() == text)
                .ok_or_else(|| {
                    let known = HARNESSES.map(Harness::id).join(", ");
                    format!("Invalid {HARNESS}: use one of {known}.")
                })
        })
        .transpose()?;
    let edit = AgentEdit {
        name,
        harness,
        provider: arguments.text(PROVIDER)?,
        model_id: arguments.text(MODEL)?,
        thinking: arguments.text(THINKING)?,
        initial_prompt,
    };
    arguments.finish(&[
        AGENT,
        NAME,
        HARNESS,
        PROVIDER,
        MODEL,
        THINKING,
        INITIAL_PROMPT,
    ])?;
    host.edit_agent(agent, target, edit)?;
    Ok(json!({AGENT: target, STATE: "edited"}))
}

fn ask_user(
    host: &Arc<dyn FloorHost>,
    agent: AgentId,
    mut arguments: Arguments,
) -> Result<Value, String> {
    let questions = arguments.questions(QUESTIONS)?;
    let question = host.ask_user(agent, questions)?;
    host.activity(agent, Activity::AskUser);
    Ok(json!({"question_id": question, STATE: "waiting_for_user"}))
}
