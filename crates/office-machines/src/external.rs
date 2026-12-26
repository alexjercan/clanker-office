//! A machine of the project: a separate program with an MCP server on its standard input and output.

use std::collections::VecDeque;
use std::ffi::OsString;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Instant;

use office_core::event::Activity;
use office_core::ids::{AgentId, MachineId};
use office_core::machine::{
    Footprint, Inspector, MachineApproval, MachineCall, MachineStatus, MachineTool, MachineView,
    SecretVariable, Spot, Sprite,
};
use office_core::text::{one_line, truncate};
use office_core::time::now;
use office_harnesses::environment::Environment;
use office_harnesses::launch::Launch;
use office_harnesses::process::{ErrorOutput, Process};
use serde_json::{Map, Value};
use tokio::runtime::Handle;
use tokio::sync::oneshot;
use tokio::task::JoinHandle;

use crate::client::{self, CALL_TIME, Client};
use crate::config::{MachineConfig, SEPARATOR};
use crate::tool::{NAME_MAX, Reply, Tool, key};
use crate::trust::{self, Secrets, Trust, TrustStore};
use crate::{Call, CallFuture, OfficeMachine};

/// Calls in the inspector window.
const CALL_LIMIT: usize = 32;
/// Text of one call in the inspector window, in bytes. The agent gets all of it.
const SHOWN_MAX: usize = 64 << 10;
const ERROR_MAX: usize = 400;

/// Where the machines of a floor run.
#[derive(Clone)]
pub(crate) struct Place {
    pub project: PathBuf,
    pub environment: Environment,
    pub store: TrustStore,
    pub runtime: Handle,
    /// Called after each change of the view. `true`: the list of tools is different.
    pub changed: Arc<dyn Fn(bool) + Send + Sync>,
}

struct State {
    /// The number of the last start or stop. An older task must not change the state.
    run: u64,
    status: MachineStatus,
    tools: Arc<Vec<Tool>>,
    calls: VecDeque<MachineCall>,
    approval: Option<MachineApproval>,
    secrets: Vec<SecretVariable>,
    connection: Option<Connection>,
}

/// A machine that runs.
#[derive(Clone)]
struct Connection {
    client: Client,
    secrets: Arc<Secrets>,
}

struct Shared {
    config: MachineConfig,
    place: Place,
    state: Mutex<State>,
}

struct Running {
    /// The machine stops when this value goes away.
    stop: oneshot::Sender<()>,
    task: JoinHandle<()>,
}

pub struct External {
    shared: Arc<Shared>,
    running: Mutex<Option<Running>>,
}

fn lock<T>(value: &Mutex<T>) -> MutexGuard<'_, T> {
    value.lock().unwrap_or_else(PoisonError::into_inner)
}

/// The name of a tool for the agents.
fn full_name(machine: &MachineId, tool: &str) -> Result<String, String> {
    let known = |c: u8| c.is_ascii_alphanumeric() || matches!(c, b'_' | b'-');
    if tool.is_empty() || !tool.bytes().all(known) {
        return Err(format!(
            "The tool name \"{tool}\" is not valid. Use letters, digits, _ and -."
        ));
    }
    let name = format!("{machine}{SEPARATOR}{tool}");
    if name.len() > NAME_MAX {
        return Err(format!(
            "The tool name \"{name}\" has {} characters. The limit is {NAME_MAX}.",
            name.len()
        ));
    }
    Ok(name)
}

/// Check the tools of a machine, and give them their full names.
fn read_tools(
    machine: &MachineId,
    definitions: Vec<Value>,
    secrets: &Secrets,
) -> Result<Vec<Tool>, String> {
    let mut tools: Vec<Tool> = Vec::new();
    for mut definition in definitions {
        secrets.hide_json(&mut definition);
        let name = definition[key::NAME]
            .as_str()
            .ok_or("A tool of the machine has no name.")?;
        let name = full_name(machine, name)?;
        if tools.iter().any(|tool| tool.name == name) {
            return Err(format!(
                "The machine has two tools with the name \"{name}\"."
            ));
        }
        if !definition[key::INPUT_SCHEMA].is_object() {
            return Err(format!("The tool \"{name}\" has no inputSchema."));
        }
        definition[key::NAME] = Value::String(name.clone());
        tools.push(Tool {
            read_only: definition[key::ANNOTATIONS][key::READ_ONLY] == Value::Bool(true),
            name,
            definition,
        });
    }
    Ok(tools)
}

fn pretty(value: &Value) -> String {
    serde_json::to_string_pretty(value).unwrap_or_else(|error| error.to_string())
}

/// The text of a result for the inspector window. JSON gets line breaks.
fn shown_result(reply: &Reply) -> String {
    let result = match reply {
        Reply::Error(text) => return text.clone(),
        Reply::Data(data) => return pretty(data),
        Reply::Result(result) => result,
    };
    let parts: Vec<String> = result[key::CONTENT]
        .as_array()
        .into_iter()
        .flatten()
        .map(|part| match part[key::TEXT].as_str() {
            Some(text) => match serde_json::from_str::<Value>(text) {
                Ok(value @ (Value::Object(_) | Value::Array(_))) => pretty(&value),
                _ => text.to_owned(),
            },
            None => format!(
                "[{}]",
                part[key::TYPE].as_str().unwrap_or("unknown content")
            ),
        })
        .collect();
    parts.join("\n")
}

impl State {
    /// The agents have no tools of this machine now.
    fn end(&mut self, status: Option<MachineStatus>) {
        if let Some(status) = status {
            self.status = status;
        }
        self.tools = Arc::default();
        self.connection = None;
    }
}

impl Shared {
    fn state(&self) -> MutexGuard<'_, State> {
        lock(&self.state)
    }

    /// Change the state and tell the floor.
    fn update(&self, change: impl FnOnce(&mut State)) {
        let tools_changed = {
            let mut state = self.state();
            let before = Arc::clone(&state.tools);
            change(&mut state);
            before != state.tools
        };
        (self.place.changed)(tools_changed);
    }

    /// End the current run and begin another one, also if it never starts a program.
    fn begin(&self, status: Option<MachineStatus>) -> u64 {
        let mut run = 0;
        self.update(|state| {
            state.run += 1;
            run = state.run;
            state.end(status);
        });
        run
    }

    /// Change the state if this run is still the current one.
    fn update_run(&self, run: u64, change: impl FnOnce(&mut State)) -> bool {
        let mut is_current = false;
        self.update(|state| {
            is_current = state.run == run;
            if is_current {
                change(state);
            }
        });
        is_current
    }

    fn end(&self, run: u64, status: MachineStatus) {
        self.update_run(run, |state| state.end(Some(status)));
    }

    /// The machine can start only with an approval of its form at this time.
    fn check(&self) -> Result<(Trust, MachineApproval, Secrets), String> {
        let place = &self.place;
        let mut approval = trust::describe(&self.config, &place.project, &place.environment)?;
        let trust = place.store.check(&approval, &self.config.id)?;
        approval.changed = trust == Trust::Changed;
        let secrets = place.store.secrets(&approval.project, &self.config.id)?;
        Ok((trust, approval, secrets))
    }

    fn secret_names(&self, secrets: &Secrets) -> Vec<SecretVariable> {
        let known = self.config.secrets.iter().map(String::as_str);
        let more = secrets
            .iter()
            .map(|(name, _)| name)
            .filter(|name| !self.config.secrets.iter().any(|known| known == name));
        known
            .chain(more)
            .map(|name| SecretVariable {
                name: name.to_owned(),
                is_set: secrets.has(name) || self.place.environment.get(name).is_some(),
            })
            .collect()
    }

    /// All for the start of the program, and the secret variables of the office environment.
    fn launch(&self, secrets: &mut Secrets) -> Result<Launch, String> {
        let place = &self.place;
        let program = trust::find_program(&self.config, &place.project, &place.environment)?;
        let mut environment = place.environment.clone();
        for (name, value) in &self.config.env {
            environment.set(name, value);
        }
        for name in &self.config.secrets {
            if secrets.has(name) {
                continue;
            }
            let value = place.environment.get(name).ok_or_else(|| {
                format!("Set the secret variable {name} in the window of the machine.")
            })?;
            // It is a secret too, so hide it in the output.
            secrets.add(name, &value.to_string_lossy());
        }
        for (name, value) in secrets.iter() {
            environment.set(name, value);
        }
        Ok(Launch {
            program,
            arguments: self.config.args.iter().map(OsString::from).collect(),
            environment,
        })
    }

    /// `run` is the number of this start. The user can stop the machine at any time, and then this task must
    /// not change the state again.
    async fn run(self: Arc<Self>, run: u64, mut stop: oneshot::Receiver<()>) {
        let this = Arc::clone(&self);
        let started = tokio::task::spawn_blocking(move || this.check()).await;
        let (approval, mut secrets) = match started {
            Ok(Ok((Trust::Approved, approval, secrets))) => (approval, secrets),
            Ok(Ok((_, approval, secrets))) => {
                let names = self.secret_names(&secrets);
                self.update_run(run, |state| {
                    state.approval = Some(approval);
                    state.secrets = names;
                    state.end(Some(MachineStatus::NeedsApproval));
                });
                return;
            }
            Ok(Err(error)) => return self.end(run, MachineStatus::Failed(error)),
            Err(error) => return self.end(run, MachineStatus::Failed(error.to_string())),
        };
        let names = self.secret_names(&secrets);
        let launch = self.launch(&mut secrets);
        // The last look before the program starts. A stop or a revoke before this point has a new number.
        let is_current = self.update_run(run, |state| {
            state.approval = Some(approval);
            state.secrets = names;
        });
        if !is_current {
            return;
        }
        let started = launch.and_then(|launch| {
            Process::start(&launch, &self.place.project, ErrorOutput::Capture)
                .map_err(|error| format!("{}: {error}", self.config.command))
        });
        let mut process = match started {
            Ok(process) => process,
            Err(error) => return self.end(run, MachineStatus::Failed(error)),
        };
        let secrets = Arc::new(secrets);
        let (Some(input), Some(output), Some(errors)) = (
            process.take_input(),
            process.take_output(),
            process.take_errors(),
        ) else {
            let error = "The machine has no input or output.";
            return self.end(run, MachineStatus::Failed(error.into()));
        };
        let last_error = client::read_errors(errors);
        let (client, mut ended) = Client::start(input, output);
        let mut changes = client.tools_changed();
        let connection = Connection {
            client: client.clone(),
            secrets: Arc::clone(&secrets),
        };
        let list = async {
            let definitions = client.tools().await?;
            read_tools(&self.config.id, definitions, &secrets)
        };
        let open = async {
            client.initialize().await?;
            list.await
        };
        let mut result = tokio::select! {
            _ = &mut stop => None,
            tools = open => Some(tools),
        };
        let failure = loop {
            match result {
                None => break None,
                Some(Err(error)) => break Some(error),
                Some(Ok(tools)) => {
                    self.update_run(run, |state| {
                        state.status = MachineStatus::Ready;
                        if *state.tools != tools {
                            state.tools = Arc::new(tools);
                        }
                        state.connection = Some(connection.clone());
                    });
                }
            }
            result = tokio::select! {
                _ = &mut stop => None,
                reason = &mut ended => Some(Err(reason.unwrap_or_default())),
                _ = changes.changed() => {
                    let list = async {
                        let definitions = client.tools().await?;
                        read_tools(&self.config.id, definitions, &secrets)
                    };
                    tokio::select! {
                        _ = &mut stop => None,
                        tools = list => Some(tools),
                    }
                }
            };
        };
        // Stop new calls first, because the end of the process takes some time.
        self.update_run(run, |state| state.end(None));
        process.stop().await;
        if let Some(reason) = failure {
            let detail = lock(&last_error).clone();
            let text = one_line(&secrets.hide(&format!("{reason} {detail}")), ERROR_MAX);
            self.end(run, MachineStatus::Failed(text));
        }
    }

    /// Send one call, and keep it for the inspector window.
    async fn call(
        &self,
        agent: Option<AgentId>,
        tool: String,
        arguments: Map<String, Value>,
    ) -> Reply {
        let connection = self.state().connection.clone();
        let Some(Connection { client, secrets }) = connection else {
            return Reply::Error(format!(
                "The machine \"{}\" does not run.",
                self.config.name
            ));
        };
        let prefix = format!("{}{SEPARATOR}", self.config.id);
        let short = tool.strip_prefix(&prefix).unwrap_or(&tool);
        let arguments = Value::Object(arguments);
        let started_at = now();
        let clock = Instant::now();
        let reply = match client.call(short, arguments.clone(), CALL_TIME).await {
            Ok(mut result) => {
                secrets.hide_json(&mut result);
                Reply::Result(result)
            }
            Err(error) => Reply::Error(secrets.hide(&error)),
        };
        let shown = |text: &str| truncate(text, SHOWN_MAX).into_owned();
        let call = MachineCall {
            agent,
            tool,
            arguments: shown(&secrets.hide(&pretty(&arguments))),
            result: shown(&shown_result(&reply)),
            failed: reply.is_error(),
            started_at,
            duration_ms: u64::try_from(clock.elapsed().as_millis()).unwrap_or(u64::MAX),
        };
        self.update(|state| {
            if state.calls.len() == CALL_LIMIT {
                state.calls.pop_front();
            }
            state.calls.push_back(call);
        });
        reply
    }
}

impl External {
    /// It does nothing before `start`.
    pub(crate) fn new(config: MachineConfig, place: Place) -> Self {
        Self {
            shared: Arc::new(Shared {
                config,
                place,
                state: Mutex::new(State {
                    run: 0,
                    status: MachineStatus::Starting,
                    tools: Arc::default(),
                    calls: VecDeque::new(),
                    approval: None,
                    secrets: Vec::new(),
                    connection: None,
                }),
            }),
            running: Mutex::new(None),
        }
    }

    pub(crate) fn config(&self) -> &MachineConfig {
        &self.shared.config
    }

    /// Start the machine, or start it again. Without an approval it stops before the program starts.
    pub(crate) fn start(&self) {
        let (stop, stopped) = oneshot::channel();
        let mut running = lock(&self.running);
        let last = running.take();
        let shared = Arc::clone(&self.shared);
        let run = shared.begin(Some(MachineStatus::Starting));
        let task = self.shared.place.runtime.spawn(async move {
            if let Some(Running { stop, task }) = last {
                drop(stop);
                let _ = task.await;
            }
            shared.run(run, stopped).await;
        });
        *running = Some(Running { stop, task });
    }

    /// End the program. The task ends after the process.
    pub(crate) fn stop(&self) -> Option<JoinHandle<()>> {
        self.end_run(None)
    }

    fn end_run(&self, status: Option<MachineStatus>) -> Option<JoinHandle<()>> {
        let mut running = lock(&self.running);
        self.shared.begin(status);
        let Running { stop, task } = running.take()?;
        drop(stop);
        Some(task)
    }

    /// Give the form that the window shows now.
    pub(crate) fn approval(&self) -> Option<MachineApproval> {
        self.shared.state().approval.clone()
    }

    pub(crate) fn refuse(&self) {
        drop(self.end_run(Some(MachineStatus::Refused)));
    }

    pub(crate) fn is_refused(&self) -> bool {
        self.shared.state().status == MachineStatus::Refused
    }

    /// A call of the user from the inspector window.
    pub(crate) fn test(&self, tool: String, arguments: Map<String, Value>) {
        let shared = Arc::clone(&self.shared);
        self.shared.place.runtime.spawn(async move {
            shared.call(None, tool, arguments).await;
        });
    }
}

impl OfficeMachine for External {
    fn id(&self) -> &MachineId {
        &self.shared.config.id
    }

    fn name(&self) -> &str {
        &self.shared.config.name
    }

    fn sprite(&self) -> Sprite {
        self.shared.config.sprite.clone()
    }

    fn footprint(&self) -> Footprint {
        self.shared.config.bay.footprint()
    }

    fn spots(&self) -> Vec<Spot> {
        self.shared.config.bay.spots().to_vec()
    }

    fn inspector(&self) -> Inspector {
        Inspector::Generic
    }

    fn tools(&self) -> Arc<Vec<Tool>> {
        Arc::clone(&self.shared.state().tools)
    }

    /// The activity comes before the call, because the call can take some time.
    fn call(&self, call: Call) -> CallFuture {
        let shared = Arc::clone(&self.shared);
        let activity = self.activity(&call.tool);
        Box::pin(async move {
            if let Some(activity) = activity {
                call.host.activity(call.agent, activity);
            }
            shared
                .call(Some(call.agent), call.tool, call.arguments)
                .await
        })
    }

    fn activity(&self, tool: &str) -> Option<Activity> {
        Some(Activity::Machine {
            machine: self.id().clone(),
            tool: tool.to_owned(),
        })
    }

    fn view(&self) -> MachineView {
        let state = self.shared.state();
        MachineView {
            id: self.id().clone(),
            name: self.name().to_owned(),
            sprite: self.sprite(),
            footprint: self.footprint(),
            spots: self.spots(),
            inspector: self.inspector(),
            status: state.status.clone(),
            tools: state
                .tools
                .iter()
                .map(|tool| MachineTool {
                    name: tool.name.clone(),
                    description: tool.description().to_owned(),
                })
                .collect(),
            calls: state.calls.iter().cloned().collect(),
            approval: state.approval.clone(),
            secrets: state.secrets.clone(),
        }
    }
}
