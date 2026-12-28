//! Commands configured in the floor's private state folder.

use std::collections::BTreeMap;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::time::Duration;

use office_core::state::StateFolder;
use office_core::time;
use office_harnesses::environment::Environment;
use office_harnesses::launch::Launch;
use office_harnesses::process::Process;
use serde::Deserialize;
use serde_json::{Value, json};
use tokio::io::AsyncWriteExt;
use tokio::sync::mpsc;

const CONFIG: &str = "hooks.json";
const LOG: &str = "hooks.log";
pub(crate) const QUEUE: usize = 256;
const LOG_MAX: u64 = 256 * 1024;
const TIMEOUT: Duration = Duration::from_secs(30);

#[derive(Clone, Copy)]
pub(crate) enum Event {
    TodoCreated,
    TodoUpdated,
    TodoCompleted,
    TodoDeleted,
    TicketCreated,
    TicketPlanned,
    TicketDeclined,
    TicketCompleted,
    MailSent,
    MailReplied,
    FileAdded,
    WorkSubmitted,
    WorkApproved,
    WorkSentBack,
}

impl Event {
    const ALL: [Self; 14] = [
        Self::TodoCreated,
        Self::TodoUpdated,
        Self::TodoCompleted,
        Self::TodoDeleted,
        Self::TicketCreated,
        Self::TicketPlanned,
        Self::TicketDeclined,
        Self::TicketCompleted,
        Self::MailSent,
        Self::MailReplied,
        Self::FileAdded,
        Self::WorkSubmitted,
        Self::WorkApproved,
        Self::WorkSentBack,
    ];

    const fn fields(self) -> (&'static str, &'static str, &'static str) {
        match self {
            Self::TodoCreated => ("whiteboard", "todo.created", "todo"),
            Self::TodoUpdated => ("whiteboard", "todo.updated", "todo"),
            Self::TodoCompleted => ("whiteboard", "todo.completed", "todo"),
            Self::TodoDeleted => ("whiteboard", "todo.deleted", "todo"),
            Self::TicketCreated => ("tickets", "ticket.created", "ticket"),
            Self::TicketPlanned => ("tickets", "ticket.planned", "ticket"),
            Self::TicketDeclined => ("tickets", "ticket.declined", "ticket"),
            Self::TicketCompleted => ("tickets", "ticket.completed", "ticket"),
            Self::MailSent => ("mail", "mail.sent", "mail"),
            Self::MailReplied => ("mail", "mail.replied", "mail"),
            Self::FileAdded => ("printer", "file.added", "file"),
            Self::WorkSubmitted => ("work", "work.submitted", "work"),
            Self::WorkApproved => ("work", "work.approved", "work"),
            Self::WorkSentBack => ("work", "work.sent_back", "work"),
        }
    }
}

pub(crate) struct Hook {
    pub change: u64,
    pub event: Event,
    pub origin: &'static str,
    pub at: i64,
    pub item: Value,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Machine {
    on: BTreeMap<String, Vec<Invocation>>,
}

#[derive(Deserialize)]
#[serde(untagged)]
enum Invocation {
    Program(String),
    Arguments(Vec<String>),
}

impl Invocation {
    fn argv(&self) -> &[String] {
        match self {
            Self::Program(program) => std::slice::from_ref(program),
            Self::Arguments(argv) => argv,
        }
    }
}

fn expand(value: &str, home: Option<&Path>) -> Result<PathBuf, String> {
    match value.strip_prefix("~/") {
        None => Ok(PathBuf::from(value)),
        Some(path) => home
            .map(|home| home.join(path))
            .ok_or_else(|| "No home directory for ~/.".into()),
    }
}

struct Context<'a> {
    project: &'a Path,
    folder: &'a StateFolder,
    home: Option<&'a Path>,
    event: &'a str,
    origin: &'a str,
}

impl Context<'_> {
    async fn execute(
        &self,
        invocation: &Invocation,
        input: &[u8],
        timeout: Duration,
    ) -> Result<(), String> {
        let (program, args) = invocation
            .argv()
            .split_first()
            .ok_or("Empty hook command.")?;
        if program.is_empty() {
            return Err("Empty hook program.".into());
        }
        let program = expand(program, self.home)?;
        // A bare program uses PATH. Resolve explicitly relative executable paths before setting cwd.
        let program = if program.is_relative() && program.components().count() > 1 {
            self.project.join(program)
        } else {
            program
        };
        let args = args
            .iter()
            .map(|arg| expand(arg, self.home))
            .collect::<Result<Vec<_>, _>>()?;
        let mut environment = Environment::inherit();
        environment.set("CLANKER_OFFICE_EVENT", self.event);
        environment.set("CLANKER_OFFICE_ORIGIN", self.origin);
        environment.set("CLANKER_OFFICE_PROJECT", self.project);
        environment.set("CLANKER_OFFICE_STATE_DIR", self.folder.path());
        let launch = Launch {
            program,
            arguments: args.into_iter().map(PathBuf::into_os_string).collect(),
            environment,
        };
        let program = launch.program.display();
        let mut process = Process::start_quiet(&launch, self.project)
            .map_err(|error| format!("{program}: {error}"))?;
        let mut stdin = process.take_input().ok_or("No hook stdin.")?;
        let done = tokio::time::timeout(timeout, async {
            let written = stdin.write_all(input).await;
            drop(stdin);
            process.wait_for_exit().await;
            written
        })
        .await;
        if done.is_err() {
            process.request_kill();
        }
        let status = process.finish().await;
        match done {
            Err(_) => Err(format!("{program} timed out.")),
            Ok(_) if status != Some(0) => {
                let reason = status.map_or_else(
                    || "was stopped".to_owned(),
                    |code| format!("exited with code {code}"),
                );
                Err(format!("{program} {reason}."))
            }
            Ok(Err(error)) if error.kind() != ErrorKind::BrokenPipe => Err(error.to_string()),
            Ok(_) => Ok(()),
        }
    }
}

fn log(folder: &StateFolder, error: &str) {
    let text = office_core::text::prefix(error, 1024).replace(['\n', '\r'], " ");
    let line = format!("{} {text}\n", time::now());
    let path = folder.file(LOG);
    if path
        .metadata()
        .is_ok_and(|data| data.len() + line.len() as u64 > LOG_MAX)
    {
        let _ = folder.replace(LOG, line.as_bytes());
    } else {
        let _ = folder.append(LOG, line.as_bytes());
    }
}

/// One command runs at a time in each floor. The engine only sends saved events.
pub(crate) async fn run(mut receiver: mpsc::Receiver<Hook>, folder: StateFolder, project: PathBuf) {
    let home = std::env::home_dir();
    while let Some(hook) = receiver.recv().await {
        let (machine, event, entity) = hook.event.fields();
        let data = match folder.read(CONFIG) {
            Ok(None) => continue,
            Ok(Some(data)) => data,
            Err(error) => {
                log(&folder, &format!("{CONFIG}: {error}"));
                continue;
            }
        };
        let config: BTreeMap<String, Machine> = match serde_json::from_slice(&data) {
            Ok(config) => config,
            Err(error) => {
                log(&folder, &format!("{CONFIG}: {error}"));
                continue;
            }
        };
        for (name, machine) in &config {
            let mut events = Event::ALL
                .into_iter()
                .map(Event::fields)
                .filter(|(known, _, _)| *known == name)
                .peekable();
            if events.peek().is_none() {
                log(&folder, &format!("{CONFIG}: unknown machine {name:?}."));
                continue;
            }
            let events: Vec<_> = events.map(|(_, name, _)| name).collect();
            for event_name in machine.on.keys() {
                if !events.contains(&event_name.as_str()) {
                    log(
                        &folder,
                        &format!("{CONFIG}: unknown event {event_name:?} for machine {name:?}."),
                    );
                }
            }
        }
        let Some(commands) = config
            .get(machine)
            .and_then(|machine| machine.on.get(event))
        else {
            continue;
        };
        let input = json!({
            "event": event, "origin": hook.origin, "project": project,
            "at": hook.at, (entity): hook.item,
        })
        .to_string();
        let context = Context {
            project: &project,
            folder: &folder,
            home: home.as_deref(),
            event,
            origin: hook.origin,
        };
        for command in commands {
            if let Err(error) = context.execute(command, input.as_bytes(), TIMEOUT).await {
                log(&folder, &format!("{event}: {error}"));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(unix)]
    #[tokio::test]
    async fn a_timeout_stops_the_hook_and_its_child() {
        let config: Machine = serde_json::from_str(
            r#"{"on":{"todo.created":["~/hook.sh",["/bin/sh","-c","sleep 10 & echo $! > child; wait"]]}}"#,
        )
        .unwrap();
        let commands = &config.on["todo.created"];
        assert_eq!(commands[0].argv(), ["~/hook.sh"]);
        let root = tempfile::tempdir().unwrap();
        let folder = StateFolder::create(root.path().join("private")).unwrap();
        let context = Context {
            project: root.path(),
            folder: &folder,
            home: Some(root.path()),
            event: "todo.created",
            origin: "agent",
        };
        let expanded = expand(&commands[0].argv()[0], context.home).unwrap();
        assert_eq!(expanded, root.path().join("hook.sh"));
        let error = context
            .execute(&commands[1], b"{}", Duration::from_secs(1))
            .await
            .unwrap_err();
        assert!(error.ends_with("timed out."), "{error}");
        let pid: u32 = std::fs::read_to_string(root.path().join("child"))
            .unwrap()
            .trim()
            .parse()
            .unwrap();
        let gone = async {
            loop {
                let listing = tokio::process::Command::new("ps")
                    .args(["-p", &pid.to_string(), "-o", "stat="])
                    .output()
                    .await
                    .unwrap();
                let state = String::from_utf8_lossy(&listing.stdout);
                // The system can keep an exited descendant until its new parent reaps it.
                if state.trim().is_empty() || state.trim_start().starts_with('Z') {
                    break;
                }
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        };
        tokio::time::timeout(Duration::from_secs(2), gone)
            .await
            .expect("the hook's child stopped");
        log(&folder, &error);
        let data = folder.read(LOG).unwrap().unwrap();
        assert!(String::from_utf8_lossy(&data).contains("timed out."));
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn a_successful_hook_can_close_stdin_before_reading_the_payload() {
        let root = tempfile::tempdir().unwrap();
        let folder = StateFolder::create(root.path().join("private")).unwrap();
        let context = Context {
            project: root.path(),
            folder: &folder,
            home: None,
            event: "todo.created",
            origin: "agent",
        };
        let command = Invocation::Arguments(vec!["/bin/sh".into(), "-c".into(), ":".into()]);
        let input = vec![b'x'; 1024 * 1024];
        context
            .execute(&command, &input, Duration::from_secs(2))
            .await
            .unwrap();
        let command = Invocation::Arguments(vec!["/bin/sh".into(), "-c".into(), "exit 4".into()]);
        let error = context
            .execute(&command, &input, Duration::from_secs(2))
            .await
            .unwrap_err();
        assert!(error.ends_with("exited with code 4."), "{error}");
    }

    #[tokio::test]
    async fn unknown_machine_and_event_names_are_logged() {
        let root = tempfile::tempdir().unwrap();
        let folder = StateFolder::create(root.path().join("private")).unwrap();
        folder
            .replace(
                CONFIG,
                br#"{
            "whitebord": {"on": {"todo.created": []}},
            "whiteboard": {"on": {"todo.creatd": [], "todo.created": []}}
        }"#,
            )
            .unwrap();
        let (sender, receiver) = mpsc::channel(1);
        sender
            .send(Hook {
                change: 1,
                event: Event::TodoCreated,
                origin: "user",
                at: 1,
                item: json!({}),
            })
            .await
            .unwrap();
        drop(sender);
        run(receiver, folder.clone(), root.path().to_path_buf()).await;

        let output = folder.read(LOG).unwrap().unwrap();
        let output = String::from_utf8(output).unwrap();
        assert!(
            output.contains(r#"hooks.json: unknown machine "whitebord"."#),
            "{output}"
        );
        assert!(
            output.contains(r#"hooks.json: unknown event "todo.creatd" for machine "whiteboard"."#),
            "{output}"
        );
        assert_eq!(output.lines().count(), 2);
    }
}
