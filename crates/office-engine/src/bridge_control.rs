//! User controls exposed by the authenticated local bridge.

use office_core::api::{
    Command, FileChange, FloorApi, MachineChange, MailChange, Outcome, TicketChange,
};
use office_core::machine::{Inspector, MachineCall, MachineStatus, MachineView, SecretValue};
use office_core::rack::{CommandRow, command_line};
use office_mcp::browser::bridge::ERROR_INVALID;
use office_mcp::browser::push::{Control, RequiredSecret};
use serde_json::{Value, json};

use crate::floor::Shared;
use crate::text;

impl Shared {
    pub fn bridge_control(&self, action: Control) -> Result<Value, String> {
        use Control::*;
        if self.is_closing() {
            return Err(text::NOT_OPEN.into());
        }
        let command = match action {
            CommandList => {
                let rows = self.rack_commands()?;
                let commands: Vec<_> = rows.iter().map(command_json).collect();
                return Ok(json!({"commands": commands}));
            }
            CommandCreate { form } => {
                return self
                    .save_rack_command(None, form)
                    .map(|id| json!({"command": id}));
            }
            CommandUpdate { id, form } => {
                return self
                    .save_rack_command(Some(id), form)
                    .map(|id| json!({"command": id}));
            }
            CommandDelete { id } => return self.delete_rack_command(id).map(|()| json!({})),
            CommandStart { id } => {
                let job = self.start_rack_command(id)?;
                return Ok(json!({"key": {"agent": null, "id": job}}));
            }
            CommandStop { id } => {
                return self.stop_rack_command(id).map(|jobs| json!({"jobs": jobs}));
            }
            JobList => return Ok(json!({"jobs": self.rack_jobs()})),
            JobStop { key } => return self.rack_stop(key).map(|job| json!({"job": job})),
            JobDelete { key } => return self.rack_delete(key).map(|()| json!({})),

            MachineList => {
                let view = self.view();
                let machines: Vec<_> = view
                    .machines
                    .machines
                    .iter()
                    .filter(|machine| machine.inspector == Inspector::Generic)
                    .map(machine_json)
                    .collect();
                return Ok(json!({"machines": machines, "problem": view.machines.problem}));
            }
            MachineCalls { id, limit } => {
                let view = self.view();
                let machine = view
                    .machines
                    .machines
                    .iter()
                    .find(|machine| machine.id == id && machine.inspector == Inspector::Generic)
                    .ok_or("Unknown custom machine.")?;
                let limit = limit.map_or(8, |limit| limit.get());
                let start = machine.calls.len().saturating_sub(limit);
                let calls: Vec<_> = machine.calls[start..].iter().map(call_json).collect();
                return Ok(json!({"calls": calls}));
            }
            MachineApprove { id, hash } => Command::Machine {
                machine: id,
                change: MachineChange::Approve { hash },
            },
            MachineRefuse { id } => Command::Machine {
                machine: id,
                change: MachineChange::Refuse,
            },
            MachineRevoke { id } => Command::Machine {
                machine: id,
                change: MachineChange::Revoke,
            },
            MachineRefresh { id } => Command::Machine {
                machine: id,
                change: MachineChange::Refresh,
            },
            MachineTest {
                id,
                tool,
                arguments,
            } => Command::Machine {
                machine: id,
                change: MachineChange::Test {
                    tool,
                    arguments: Value::Object(arguments).to_string(),
                },
            },
            MachineSetSecret { id, name, value } => Command::Machine {
                machine: id,
                change: MachineChange::SetSecret {
                    name,
                    value: match value {
                        RequiredSecret::Set(value) => Some(SecretValue(value)),
                        RequiredSecret::Remove(()) => None,
                    },
                },
            },

            AgentList => {
                let view = self.view();
                let agents: Vec<_> = view.agents.iter().map(|agent| {
                    let summary = &agent.summary;
                    json!({
                        "id": summary.id,
                        "desk": summary.desk,
                        "state": summary.state(),
                        "status": summary.status,
                        "form": {
                            "name": summary.name, "config": summary.config, "avatar": summary.avatar,
                            "parent": summary.parent, "compact_threshold": summary.compact_threshold,
                            "auto_claim_todos": summary.auto_claim_todos,
                            "initial_prompt": agent.initial_prompt, "skills": agent.skills,
                        },
                    })
                }).collect();
                return Ok(json!({"agents": agents}));
            }
            AgentHire { desk, form } => Command::Hire { desk, form },
            AgentEdit { id, form } => Command::Edit { agent: id, form },
            AgentFire { id } => Command::Fire { agent: id },
            AgentMessage { id, text } => Command::Prompt { agent: id, text },
            AgentStop { id } => Command::Cancel { agent: id },
            AgentCompact { id, instructions } => Command::Compact {
                agent: id,
                instructions,
            },
            AgentClear { id } => Command::Reset { agent: id },
            PrinterList => {
                let printer = self.lock().view_printer();
                let files: Vec<_> = printer
                    .newest()
                    .into_iter()
                    .map(|file| {
                        let mut entry = file.json();
                        entry["kept"] = json!(file.file.kept);
                        entry
                    })
                    .collect();
                return Ok(json!({"files": files}));
            }
            PrinterKeep { id, kept } => Command::File(FileChange::Keep { file: id, kept }),
            PrinterDelete { id } => Command::File(FileChange::Delete { file: id }),
            TicketList { status } => {
                let state = self.lock();
                return Ok(state.tickets.list_json(&state.todos, status));
            }
            TicketDelete { id } => Command::Ticket(TicketChange::Delete { ticket: id }),
            MailArchive { id, archived } => {
                Command::Mail(MailChange::Archive { mail: id, archived })
            }
            MailDelete { id } => Command::Mail(MailChange::Delete { mail: id }),
            SettingsGet | SettingsSet { .. } => return Err(ERROR_INVALID.into()),
        };
        match self.execute(command)? {
            Outcome::Hired(id) => Ok(json!({"agent": id})),
            _ => Ok(json!({})),
        }
    }
}

fn machine_json(machine: &MachineView) -> Value {
    let (status, error) = match &machine.status {
        MachineStatus::NeedsApproval => ("needs_approval", None),
        MachineStatus::Refused => ("refused", None),
        MachineStatus::Starting => ("starting", None),
        MachineStatus::Ready => ("ready", None),
        MachineStatus::Failed(error) => ("failed", Some(error)),
    };
    json!({
        "id": machine.id, "name": machine.name, "bay": machine.bay, "status": status, "error": error,
        "approval": machine.approval.as_ref().map(|approval| json!({
            "hash": approval.hash, "project": approval.project, "command": approval.command,
            "args": approval.args, "env": approval.env, "secrets": approval.secrets,
            "files": approval.files, "note": approval.note, "changed": approval.changed,
        })),
        "tools": machine.tools.iter().map(|tool| json!({
            "name": tool.name, "description": tool.description,
        })).collect::<Vec<_>>(),
        "secrets": machine.secrets.iter().map(|secret| json!({
            "name": secret.name, "is_set": secret.is_set,
        })).collect::<Vec<_>>(),
    })
}

fn call_json(call: &MachineCall) -> Value {
    json!({
        "agent": call.agent, "tool": call.tool, "arguments": call.arguments,
        "result": call.result, "failed": call.failed, "started_at": call.started_at,
        "duration_ms": call.duration_ms,
    })
}

fn command_json(row: &CommandRow) -> Value {
    let command = &row.command;
    json!({
        "id": command.id,
        "form": {
            "name": command.name, "description": command.description,
            "line": command_line(&command.command), "cwd": command.cwd.as_deref().unwrap_or("."),
            "profile": command.profile(), "timeout_seconds": command.timeout(),
            "singleton": command.singleton,
        },
        "active": row.active, "result": row.result,
    })
}
