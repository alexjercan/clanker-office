//! The names that the harnesses give to the tools of Clanker, and the titles of to-do calls.

use office_core::ids::{AgentId, TodoId};
use office_core::todo::{TodoStatus, key};
use office_harnesses::protocol::MCP_NAME;
use office_machines::builtin;
use office_mcp::tools;
use serde_json::Value;

const SEPARATORS: [&str; 7] = ["mcp__N__", "mcp_N_", "N__", "N_", "N-", "N.", "N/"];
const NAME_MARK: &str = "N";

const TODO_TOOLS: [&str; 6] = [
    builtin::TODO_CREATE,
    builtin::TODO_LIST,
    builtin::TODO_GET,
    builtin::TODO_CLAIM,
    builtin::TODO_UPDATE,
    builtin::TODO_DELETE,
];
const OTHER_TOOLS: [&str; 26] = [
    tools::LIST_AGENTS,
    tools::LIST_SKILLS,
    tools::SEND_MESSAGE,
    tools::EDIT_AGENT,
    tools::ASK_USER,
    builtin::ATTACH_FILES,
    builtin::PREVIEW_FILE,
    builtin::PRINTER_LIST,
    builtin::PRINTER_GET,
    builtin::BACKGROUND_START,
    builtin::BACKGROUND_LIST,
    builtin::BACKGROUND_OUTPUT,
    builtin::BACKGROUND_STOP,
    builtin::BACKGROUND_DELETE,
    builtin::TICKET_LIST,
    builtin::TICKET_GET,
    builtin::TICKET_PLAN,
    builtin::TICKET_DECLINE,
    builtin::WORK_START,
    builtin::WORK_GET,
    builtin::WORK_UPDATE,
    builtin::WORK_SUBMIT,
    builtin::WORK_REPLY,
    builtin::WORK_COMMENT,
    builtin::WORK_SEND_BACK,
    builtin::WORK_APPROVE,
];

/// The name without the prefix of the MCP server.
fn plain(name: &str) -> Option<&str> {
    SEPARATORS
        .iter()
        .find_map(|form| name.strip_prefix(&form.replace(NAME_MARK, MCP_NAME)))
}

/// Is this a tool of the MCP server of Clanker? The server reports its own calls.
pub fn is_clanker(name: &str) -> bool {
    plain(name).is_some()
        || TODO_TOOLS.iter().chain(&OTHER_TOOLS).any(|tool| {
            name.strip_suffix(tool)
                .is_some_and(|rest| rest.is_empty() || rest.contains(MCP_NAME))
        })
}

pub fn is_todo(name: &str) -> bool {
    TODO_TOOLS.contains(&plain(name).unwrap_or(name))
}

pub fn is_send_message(name: &str) -> bool {
    plain(name).unwrap_or(name) == tools::SEND_MESSAGE
}

/// The title of a to-do call, or `None` for another tool.
pub fn todo_title(
    name: &str,
    input: &Value,
    agent_name: impl Fn(AgentId) -> Option<String>,
) -> Option<String> {
    let name = plain(name).unwrap_or(name);
    let tool = *TODO_TOOLS.iter().find(|tool| **tool == name)?;
    let id = || {
        let id = input.get(key::ID).and_then(Value::as_u64);
        id.and_then(|id| TodoId::new(id.try_into().ok()?))
            .map_or_else(|| "?".to_owned(), |id| id.to_string())
    };
    let text = |field: &str| input.get(field).and_then(Value::as_str);
    Some(match tool {
        builtin::TODO_CREATE => match text(key::TITLE) {
            Some(title) => format!("Create to-do: {title}"),
            None => "Create to-do".to_owned(),
        },
        builtin::TODO_LIST => "List project to-dos".to_owned(),
        builtin::TODO_UPDATE => match (input.get(key::ASSIGNED), text(key::STATUS)) {
            (Some(Value::Null), _) => format!("Assign to-do #{} to Unassigned", id()),
            (Some(agent), _) => {
                let known = agent
                    .as_u64()
                    .and_then(|agent| AgentId::new(agent.try_into().ok()?))
                    .and_then(agent_name);
                let agent = known.unwrap_or_else(|| format!("agent #{agent}"));
                format!("Assign to-do #{} to {agent}", id())
            }
            (None, status) => match status.and_then(|status| status.parse::<TodoStatus>().ok()) {
                Some(status) => format!("Update to-do #{}: {}", id(), status.label()),
                None => format!("Update to-do #{}", id()),
            },
        },
        builtin::TODO_DELETE => format!("Delete to-do #{}", id()),
        builtin::TODO_CLAIM => format!("Claim to-do #{}", id()),
        _ => format!("Read to-do #{}", id()),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn each_harness_has_its_own_prefix() {
        for name in [
            "send_message",
            "mcp__clanker__send_message",
            "mcp_clanker_send_message",
            "clanker-send_message",
            "clanker/send_message",
        ] {
            assert!(is_send_message(name) && is_clanker(name), "{name}");
        }
        assert!(is_clanker("MCP clanker: todo_get") && is_clanker("clanker__radar_scan"));
        assert!(!is_clanker("Bash") && !is_clanker("other_todo_get"));
        assert!(!is_send_message("other/send_message"));
    }

    #[test]
    fn todo_calls_have_a_title() {
        let name = |id: AgentId| (id.get() == 2).then(|| "Ada".to_owned());
        for (tool, input, title) in [
            ("todo_create", json!({"title": "Fix"}), "Create to-do: Fix"),
            ("clanker_todo_list", json!({}), "List project to-dos"),
            (
                "todo_update",
                json!({"id": 3, "assigned_to": 2}),
                "Assign to-do #3 to Ada",
            ),
            (
                "todo_update",
                json!({"id": 3, "assigned_to": 9}),
                "Assign to-do #3 to agent #9",
            ),
            (
                "todo_update",
                json!({"id": 3, "assigned_to": null}),
                "Assign to-do #3 to Unassigned",
            ),
            (
                "todo_update",
                json!({"id": 3, "status": "in_progress"}),
                "Update to-do #3: In progress",
            ),
            ("todo_claim", json!({"id": 3}), "Claim to-do #3"),
            ("todo_get", json!({"id": 3}), "Read to-do #3"),
        ] {
            assert_eq!(todo_title(tool, &input, name).as_deref(), Some(title));
        }
        assert_eq!(todo_title("Bash", &json!({}), name), None);
    }
}
