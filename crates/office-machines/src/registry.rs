//! All machines of one floor.

use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError, Weak};
use std::time::Duration;

use office_core::ids::MachineId;
use office_core::machine::MachinesView;
use office_core::state::Folders;
use office_harnesses::environment::Environment;
use serde_json::Value;
use tokio::runtime::Handle;
use tokio::sync::watch;
use tokio::task::JoinHandle;

use crate::OfficeMachine;
use crate::builtin;
use crate::config::{self, MachineConfig, check_variable};
use crate::external::{External, Place};
use crate::tool::Tool;
use crate::trust::TrustStore;

/// How often to look for a change of the machine file.
const WATCH_INTERVAL: Duration = Duration::from_secs(2);

pub struct MachineOptions {
    /// The resolved path of the project.
    pub project: PathBuf,
    pub folders: Folders,
    pub environment: Environment,
    pub runtime: Handle,
    /// It gets the errors of work that runs after a command returned.
    pub notify: Arc<dyn Fn(String) + Send + Sync>,
}

#[derive(Default)]
struct Externals {
    machines: Vec<Arc<External>>,
    problem: Option<String>,
    is_closed: bool,
}

pub struct Machines {
    fixed: Vec<Arc<dyn OfficeMachine>>,
    place: Place,
    notify: Arc<dyn Fn(String) + Send + Sync>,
    externals: Mutex<Externals>,
    revision: Arc<AtomicU64>,
    tools: Arc<watch::Sender<u64>>,
    watcher: Mutex<Option<JoinHandle<()>>>,
}

fn unknown(id: &MachineId) -> String {
    format!("There is no external machine with the ID \"{id}\".")
}

fn is_tool_of(machine: &External, tool: &str) -> bool {
    machine.tools().iter().any(|known| known.name == tool)
}

impl Machines {
    /// The fixed machines work at once. `open` adds the machines of the project.
    pub fn new(options: MachineOptions) -> Self {
        let revision = Arc::new(AtomicU64::new(1));
        let tools = Arc::new(watch::Sender::new(0));
        let changed = {
            let (revision, tools) = (Arc::clone(&revision), Arc::clone(&tools));
            Arc::new(move |new_tools: bool| {
                revision.fetch_add(1, Ordering::Release);
                if new_tools {
                    tools.send_modify(|count| *count += 1);
                }
            })
        };
        Self {
            fixed: builtin::machines()
                .into_iter()
                .map(|machine| Arc::new(machine) as Arc<dyn OfficeMachine>)
                .collect(),
            place: Place {
                project: options.project,
                environment: options.environment,
                store: TrustStore::new(options.folders),
                runtime: options.runtime,
                changed,
            },
            notify: options.notify,
            externals: Mutex::default(),
            revision,
            tools,
            watcher: Mutex::new(None),
        }
    }

    fn externals(&self) -> MutexGuard<'_, Externals> {
        self.externals
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
    }

    /// Read the machine file now, and again after each change. The approved machines start.
    pub fn open(self: &Arc<Self>) {
        let machines = Arc::downgrade(self);
        let project = self.place.project.clone();
        let watcher = self.place.runtime.spawn(async move {
            let mut last = None;
            let mut interval = tokio::time::interval(WATCH_INTERVAL);
            loop {
                interval.tick().await;
                let project = project.clone();
                let Ok(found) = tokio::task::spawn_blocking(move || config::read(&project)).await
                else {
                    continue;
                };
                if last.as_ref() == Some(&found) {
                    continue;
                }
                last = Some(found.clone());
                let Some(machines) = Weak::upgrade(&machines) else {
                    return;
                };
                machines.apply(found);
            }
        });
        *self.watcher.lock().unwrap_or_else(PoisonError::into_inner) = Some(watcher);
    }

    /// Machines with the same form stay as they are. After an error in the file, all machines stay as they are.
    fn apply(&self, found: Result<Vec<MachineConfig>, String>) {
        let removed: Vec<Arc<External>> = {
            let mut externals = self.externals();
            if externals.is_closed {
                return;
            }
            match found {
                Err(problem) => {
                    externals.problem = Some(problem);
                    Vec::new()
                }
                Ok(configs) => {
                    externals.problem = None;
                    let mut old = std::mem::take(&mut externals.machines);
                    for config in configs {
                        let same = old.iter().position(|machine| *machine.config() == config);
                        externals.machines.push(match same {
                            Some(place) => old.swap_remove(place),
                            None => {
                                let machine = External::new(config, self.place.clone());
                                machine.start();
                                Arc::new(machine)
                            }
                        });
                    }
                    old
                }
            }
        };
        let tools_changed = removed.iter().any(|machine| !machine.tools().is_empty());
        for machine in removed {
            drop(machine.stop());
        }
        (self.place.changed)(tools_changed);
    }

    /// It changes with each change of `view`.
    pub fn revision(&self) -> u64 {
        self.revision.load(Ordering::Acquire)
    }

    /// It changes when an external machine adds or removes tools.
    pub fn tools_changed(&self) -> watch::Receiver<u64> {
        self.tools.subscribe()
    }

    fn external(&self, id: &MachineId) -> Result<Arc<External>, String> {
        self.externals()
            .machines
            .iter()
            .find(|machine| machine.id() == id)
            .cloned()
            .ok_or_else(|| unknown(id))
    }

    /// The machine with this tool.
    pub fn find(&self, tool: &str) -> Option<Arc<dyn OfficeMachine>> {
        let has =
            |machine: &dyn OfficeMachine| machine.tools().iter().any(|known| known.name == tool);
        self.fixed
            .iter()
            .find(|machine| has(machine.as_ref()))
            .cloned()
            .or_else(|| {
                let externals = self.externals();
                let machine = externals.machines.iter().find(|m| is_tool_of(m, tool))?;
                Some(Arc::clone(machine) as Arc<dyn OfficeMachine>)
            })
    }

    pub fn fixed_tools(&self) -> Vec<Tool> {
        self.fixed
            .iter()
            .flat_map(|machine| machine.tools().to_vec())
            .collect()
    }

    pub fn external_tools(&self) -> Vec<Tool> {
        self.externals()
            .machines
            .iter()
            .flat_map(|machine| machine.tools().to_vec())
            .collect()
    }

    pub fn view(&self) -> MachinesView {
        let externals = self.externals();
        let mut external: Vec<_> = externals.machines.iter().map(|m| m.view()).collect();
        external.sort_by_key(|machine| machine.footprint.x);
        MachinesView {
            machines: self
                .fixed
                .iter()
                .map(|machine| machine.view())
                .chain(external)
                .collect(),
            problem: externals.problem.clone(),
        }
    }

    /// The user saw the form with this hash and approved it. The machine starts if nothing changed since then.
    pub fn approve(&self, id: &MachineId, hash: &str) -> Result<(), String> {
        let machine = self.external(id)?;
        let approval = machine
            .approval()
            .filter(|approval| approval.hash == hash)
            .ok_or("The command of the machine changed. Read it again before you approve it.")?;
        let (store, id, notify) = (
            self.place.store.clone(),
            id.clone(),
            Arc::clone(&self.notify),
        );
        self.place.runtime.spawn_blocking(move || {
            // The start checks the files again, so a change after this time asks again.
            match store.approve(&approval, &id) {
                Ok(()) => machine.start(),
                Err(error) => notify(format!("Could not save the approval. {error}")),
            }
        });
        Ok(())
    }

    /// Stop the machine. The next start of the floor asks again, or `refresh`.
    pub fn refuse(&self, id: &MachineId) -> Result<(), String> {
        self.external(id)?.refuse();
        Ok(())
    }

    /// Forget the approval of the user, and stop the machine. `refresh` asks again.
    pub fn revoke(&self, id: &MachineId) -> Result<(), String> {
        let machine = self.external(id)?;
        let approval = machine
            .approval()
            .ok_or("The machine has no approval to revoke.")?;
        let (store, id, notify) = (
            self.place.store.clone(),
            id.clone(),
            Arc::clone(&self.notify),
        );
        machine.refuse();
        self.place.runtime.spawn_blocking(move || {
            if let Err(error) = store.revoke(&approval.project, &id) {
                notify(format!("Could not remove the approval. {error}"));
            }
        });
        Ok(())
    }

    /// Start the machine again, and read its tools again.
    pub fn refresh(&self, id: &MachineId) -> Result<(), String> {
        self.external(id)?.start();
        Ok(())
    }

    /// Call a tool for the user. The call appears in the view with its result.
    pub fn test(&self, id: &MachineId, tool: &str, arguments: &str) -> Result<(), String> {
        let machine = self.external(id)?;
        if !is_tool_of(&machine, tool) {
            return Err(format!("The machine has no tool \"{tool}\"."));
        }
        let text = if arguments.trim().is_empty() {
            "{}"
        } else {
            arguments
        };
        match serde_json::from_str(text) {
            Ok(Value::Object(fields)) => machine.test(tool.to_owned(), fields),
            Ok(_) => return Err("The arguments must be a JSON object.".to_owned()),
            Err(error) => return Err(format!("The arguments are not valid JSON: {error}.")),
        }
        Ok(())
    }

    /// Save a secret variable in the state folder of the user, then start the machine again. `None` removes it.
    pub fn set_secret(
        &self,
        id: &MachineId,
        name: &str,
        value: Option<String>,
    ) -> Result<(), String> {
        let machine = self.external(id)?;
        check_variable(name)?;
        let (place, id, name) = (self.place.clone(), id.clone(), name.to_owned());
        let notify = Arc::clone(&self.notify);
        self.place.runtime.spawn_blocking(move || {
            match place
                .store
                .set_secret(&place.project, &id, &name, value.as_deref())
            {
                Ok(()) => machine.start(),
                Err(error) => notify(format!("Could not save the secret variable. {error}")),
            }
        });
        Ok(())
    }

    /// End all external machines.
    pub async fn close(&self) {
        if let Some(watcher) = self
            .watcher
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take()
        {
            watcher.abort();
        }
        let machines = {
            let mut externals = self.externals();
            externals.is_closed = true;
            std::mem::take(&mut externals.machines)
        };
        let tasks: Vec<_> = machines
            .iter()
            .filter_map(|machine| machine.stop())
            .collect();
        for task in tasks {
            // The only error is a panic of the task. Its process ended with it.
            let _ = task.await;
        }
    }
}
