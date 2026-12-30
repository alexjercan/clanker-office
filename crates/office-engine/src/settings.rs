//! Settings of all floors: the look, accounts, models, skills, prompts and voice.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, Weak, mpsc};
use std::thread::JoinHandle;

use office_core::account::{Account, AccountState, AccountView};
use office_core::api::{DictationEvent, DictationState, SettingsApi, VoiceCheck, VoiceView};
use office_core::content::{Content, Prompt, PromptTemplate, Skill};
use office_core::harness::Harness;
use office_core::models::{Model, ModelCatalog};
use office_core::resources::Resources;
use office_core::settings::{LookProblems, LookSettings, VoiceSettings};
use office_core::state::{Folders, StateFolder};
use office_harnesses::environment::Environment;
use office_harnesses::launch;
use office_harnesses::probe::Probe;
use office_harnesses::voice::{self, Dictation};
use tokio::runtime::Handle;
use tokio::sync::mpsc::UnboundedReceiver;
use tokio::task::AbortHandle;

use crate::floor::lock;

const DICTATION_BUSY: &str = "Wait for the last text of the dictation.";

/// A change of a file. One thread runs them in their order.
type Work = Box<dyn FnOnce(&Inner) + Send>;

#[derive(Default)]
struct State {
    look: LookSettings,
    look_problems: LookProblems,
    /// The file does not have the newest value.
    unsaved_theme: bool,
    unsaved_sounds: bool,
    unsaved_report_floor: bool,
    accounts: Vec<AccountView>,
    models: Arc<ModelCatalog>,
    models_warning: Option<String>,
    skills: Arc<Vec<Skill>>,
    prompts: Arc<Vec<Prompt>>,
    content_problem: Option<String>,
    harness_problems: BTreeMap<Harness, String>,
    voice: VoiceSettings,
    voice_warning: Option<String>,
    voice_check: VoiceCheck,
    recorder_unavailable: Option<String>,
    microphone: VoiceCheck,
    /// Only the newest check gives a result.
    voice_task: Option<AbortHandle>,
    microphone_task: Option<AbortHandle>,
    dictation: Option<(Dictation, UnboundedReceiver<DictationEvent>)>,
}

struct Inner {
    me: Weak<Inner>,
    folders: Folders,
    resources: Resources,
    environment: Environment,
    runtime: Handle,
    /// Probes and the recorder need a folder. This one has no project files.
    folder: PathBuf,
    content: Content,
    state: Mutex<State>,
}

/// The settings of the app. Dropping it waits for the last change of a file.
pub struct Settings {
    inner: Arc<Inner>,
    work: Option<mpsc::Sender<Work>>,
    worker: Option<JoinHandle<()>>,
}

impl Settings {
    /// It reads the settings files and the content for the hire form. It does not check the accounts.
    pub fn start(
        folders: Folders,
        resources: Resources,
        environment: Environment,
        runtime: Handle,
    ) -> Result<Self, String> {
        let folder = StateFolder::create(folders.app()).map_err(|error| error.to_string())?;
        let accounts = Harness::ALL.map(|harness| AccountView {
            harness,
            account: Account::new(AccountState::Checking),
            checking: false,
            unavailable: None,
        });
        let mut state = State {
            accounts: accounts.into(),
            ..State::default()
        };
        (state.look, state.look_problems) = LookSettings::load(&folders)?;
        let models = ModelCatalog::load(&folders)?;
        state.models = Arc::new(models.value);
        state.models_warning = models.warning;
        let voice = VoiceSettings::load(&folders)?;
        state.voice = voice.value;
        state.voice_warning = voice.warning;
        state.recorder_unavailable =
            voice::recorder_unavailable(&environment).map(|error| error.to_string());
        let inner = Arc::new_cyclic(|me| Inner {
            me: me.clone(),
            content: Content::new(&folders, &resources),
            folder: folder.path().to_owned(),
            folders,
            resources,
            environment,
            runtime,
            state: Mutex::new(state),
        });
        inner.read_content();
        let (work, queue) = mpsc::channel::<Work>();
        let shared = Arc::clone(&inner);
        let worker = std::thread::spawn(move || queue.iter().for_each(|work| work(&shared)));
        Ok(Self {
            inner,
            work: Some(work),
            worker: Some(worker),
        })
    }

    fn later(&self, work: impl FnOnce(&Inner) + Send + 'static) {
        if let Some(queue) = &self.work {
            // The thread ends only with this value.
            let _ = queue.send(Box::new(work));
        }
    }
}

impl Drop for Settings {
    fn drop(&mut self) {
        drop(self.work.take());
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}

impl Inner {
    /// Only the worker calls this, so an older value cannot come after a newer one.
    fn save_look(&self) {
        let (theme, sounds, report_floor) = {
            let mut state = lock(&self.state);
            let theme = std::mem::take(&mut state.unsaved_theme);
            let sounds = std::mem::take(&mut state.unsaved_sounds);
            let report_floor = std::mem::take(&mut state.unsaved_report_floor);
            (
                state.look.theme.clone().filter(|_| theme),
                sounds.then_some(state.look.sounds),
                state.look.report_floor.clone().filter(|_| report_floor),
            )
        };
        // The problem of a setting stays until its file is written.
        if let Some(theme) = theme {
            let problem = LookSettings::save_theme(&self.folders, &theme).err();
            lock(&self.state).look_problems.theme = problem;
        }
        if let Some(on) = sounds {
            let problem = LookSettings::save_sounds(&self.folders, on).err();
            lock(&self.state).look_problems.sounds = problem;
        }
        if let Some(project) = report_floor {
            let problem = LookSettings::save_report_floor(&self.folders, &project).err();
            lock(&self.state).look_problems.report_floor = problem;
        }
    }

    fn read_content(&self) {
        let skills = self.content.skills();
        let custom = self.content.custom_prompts();
        let mut problem = skills.problem.or(custom.problem);
        let mut prompts = Vec::new();
        for template in PromptTemplate::ALL {
            match self.content.template(template) {
                Ok(prompt) => prompts.push(prompt),
                Err(error) => problem = problem.or(Some(error)),
            }
        }
        prompts.extend(custom.items);
        let check = |harness| {
            let error = launch::check(harness, &self.resources, &self.environment).err()?;
            Some((harness, error.to_string()))
        };
        let harness_problems = Harness::ALL.into_iter().filter_map(check).collect();
        let mut state = lock(&self.state);
        state.skills = Arc::new(skills.items);
        state.prompts = Arc::new(prompts);
        state.content_problem = problem;
        state.harness_problems = harness_problems;
    }

    async fn check_account(self: Arc<Self>, harness: Harness) {
        let shared = Arc::clone(&self);
        let unavailable = tokio::task::spawn_blocking(move || {
            launch::check(harness, &shared.resources, &shared.environment)
                .err()
                .map(|error| error.to_string())
        })
        .await
        .unwrap_or_else(|error| Some(error.to_string()));
        if unavailable.is_some() {
            self.set_account(harness, |view| {
                view.account = Account::new(AccountState::Unavailable);
                view.unavailable = unavailable;
                view.checking = false;
            });
            return;
        }
        let models = lock(&self.state)
            .models
            .models(harness)
            .iter()
            .map(|model| model.id.clone())
            .collect();
        let mut probe = Probe::new(harness, models, self.folder.clone());
        probe.environment = self.environment.clone();
        let signed_in = || {
            self.set_account(harness, |view| {
                view.account = Account::new(AccountState::Connected);
                view.unavailable = None;
            });
        };
        let account = probe.run(signed_in).await;
        self.set_account(harness, |view| {
            view.account = account;
            view.unavailable = None;
            view.checking = false;
        });
    }

    fn set_account(&self, harness: Harness, change: impl FnOnce(&mut AccountView)) {
        let mut state = lock(&self.state);
        let view = state
            .accounts
            .iter_mut()
            .find(|view| view.harness == harness);
        if let Some(view) = view {
            change(view);
        }
    }
}

impl SettingsApi for Settings {
    fn look(&self) -> LookSettings {
        lock(&self.inner.state).look.clone()
    }

    fn save_theme(&self, theme: &str) {
        self.change_look(|state| {
            state.look.theme = Some(theme.to_owned());
            state.unsaved_theme = true;
        });
    }

    fn save_sounds(&self, on: bool) {
        self.change_look(|state| {
            state.look.sounds = on;
            state.unsaved_sounds = true;
        });
    }

    fn save_report_floor(&self, project: &Path) {
        self.change_look(|state| {
            state.look.report_floor = Some(project.to_owned());
            state.unsaved_report_floor = true;
        });
    }

    fn look_problem(&self) -> Option<String> {
        lock(&self.inner.state).look_problems.text()
    }

    fn accounts(&self) -> Vec<AccountView> {
        lock(&self.inner.state).accounts.clone()
    }

    fn refresh_accounts(&self) {
        let mut state = lock(&self.inner.state);
        for view in state.accounts.iter_mut().filter(|view| !view.checking) {
            view.checking = true;
            view.account = Account::new(AccountState::Checking);
            if let Some(inner) = self.inner.me.upgrade() {
                self.inner.runtime.spawn(inner.check_account(view.harness));
            }
        }
    }

    fn harness_problem(&self, harness: Harness) -> Option<String> {
        let state = lock(&self.inner.state);
        state.harness_problems.get(&harness).cloned()
    }

    fn models(&self) -> Arc<ModelCatalog> {
        Arc::clone(&lock(&self.inner.state).models)
    }

    fn models_warning(&self) -> Option<String> {
        lock(&self.inner.state).models_warning.clone()
    }

    fn add_model(&self, harness: Harness, model: Model) -> Result<(), String> {
        let mut state = lock(&self.inner.state);
        Arc::make_mut(&mut state.models)
            .add(harness, model.clone())
            .map_err(|error| error.to_string())?;
        drop(state);
        self.change_models(move |catalog| catalog.add(harness, model));
        Ok(())
    }

    fn remove_model(&self, harness: Harness, id: &str) -> Result<(), String> {
        Arc::make_mut(&mut lock(&self.inner.state).models).remove(harness, id);
        let id = id.to_owned();
        self.change_models(move |catalog| {
            catalog.remove(harness, &id);
            Ok(())
        });
        Ok(())
    }

    fn skills(&self) -> Arc<Vec<Skill>> {
        Arc::clone(&lock(&self.inner.state).skills)
    }

    fn prompts(&self) -> Arc<Vec<Prompt>> {
        Arc::clone(&lock(&self.inner.state).prompts)
    }

    fn content_problem(&self) -> Option<String> {
        lock(&self.inner.state).content_problem.clone()
    }

    fn refresh_content(&self) {
        self.later(Inner::read_content);
    }

    fn voice(&self) -> VoiceView {
        let state = lock(&self.inner.state);
        VoiceView {
            settings: state.voice.clone(),
            warning: state.voice_warning.clone(),
            check: state.voice_check.clone(),
            recorder: voice::RECORDER,
            recorder_unavailable: state.recorder_unavailable.clone(),
            microphone: state.microphone.clone(),
        }
    }

    fn save_voice(&self, settings: VoiceSettings) -> Result<(), String> {
        settings.check().map_err(|error| error.to_string())?;
        {
            let mut state = lock(&self.inner.state);
            if state.voice != settings {
                state.voice_check = VoiceCheck::NotChecked;
            }
            state.voice = settings.clone();
        }
        self.later(move |inner| {
            let saved = settings.save(&inner.folders);
            lock(&inner.state).voice_warning = saved.err().map(|error| error.to_string());
        });
        Ok(())
    }

    fn check_voice(&self, settings: VoiceSettings) {
        let inner = Arc::clone(&self.inner);
        let mut state = lock(&self.inner.state);
        state.voice_check = VoiceCheck::Checking;
        let task = self.inner.runtime.spawn(async move {
            let result = voice::check(settings, &inner.environment).await;
            lock(&inner.state).voice_check = check_result(result);
        });
        if let Some(old) = state.voice_task.replace(task.abort_handle()) {
            old.abort();
        }
    }

    fn check_microphone(&self) {
        let inner = Arc::clone(&self.inner);
        let mut state = lock(&self.inner.state);
        state.microphone = VoiceCheck::Checking;
        state.recorder_unavailable =
            voice::recorder_unavailable(&self.inner.environment).map(|error| error.to_string());
        let task = self.inner.runtime.spawn(async move {
            let result = voice::check_microphone(&inner.folder, &inner.environment).await;
            lock(&inner.state).microphone = check_result(result);
        });
        if let Some(old) = state.microphone_task.replace(task.abort_handle()) {
            old.abort();
        }
    }

    fn start_dictation(&self) -> Result<(), String> {
        let _runtime = self.inner.runtime.enter();
        let settings = {
            let state = lock(&self.inner.state);
            match &state.dictation {
                Some((old, _)) if old.state().recording => return Ok(()),
                Some((old, _)) if old.is_active() => return Err(DICTATION_BUSY.to_owned()),
                _ => state.voice.clone(),
            }
        };
        let started = Dictation::start(settings, &self.inner.folder, &self.inner.environment)
            .map_err(|error| error.to_string())?;
        lock(&self.inner.state).dictation = Some(started);
        Ok(())
    }

    fn stop_dictation(&self) {
        if let Some((dictation, _)) = &lock(&self.inner.state).dictation {
            dictation.stop();
        }
    }

    fn cancel_dictation(&self) {
        lock(&self.inner.state).dictation = None;
    }

    fn dictation(&self) -> DictationState {
        lock(&self.inner.state)
            .dictation
            .as_ref()
            .map_or_else(DictationState::default, |(dictation, _)| dictation.state())
    }

    fn drain_dictation(&self) -> Vec<DictationEvent> {
        let mut state = lock(&self.inner.state);
        let Some((_, events)) = &mut state.dictation else {
            return Vec::new();
        };
        std::iter::from_fn(|| events.try_recv().ok()).collect()
    }
}

impl Settings {
    /// The windows see the change at once. The file gets the newest value later, so many quick changes
    /// need only a few writes.
    fn change_look(&self, change: impl FnOnce(&mut State)) {
        change(&mut lock(&self.inner.state));
        self.later(Inner::save_look);
    }

    /// The memory has the change already. If the file does not get it, the memory goes back to the file.
    fn change_models(
        &self,
        change: impl FnOnce(&mut ModelCatalog) -> Result<(), office_core::models::ModelError>
        + Send
        + 'static,
    ) {
        self.later(move |inner| {
            let Err(warning) = ModelCatalog::change(&inner.folders, change) else {
                lock(&inner.state).models_warning = None;
                return;
            };
            let loaded = ModelCatalog::load(&inner.folders);
            let mut state = lock(&inner.state);
            state.models_warning = Some(warning);
            if let Ok(loaded) = loaded {
                state.models = Arc::new(loaded.value);
            }
        });
    }
}

fn check_result<E: std::fmt::Display>(result: Result<(), E>) -> VoiceCheck {
    match result {
        Ok(()) => VoiceCheck::Ready,
        Err(error) => VoiceCheck::Failed(error.to_string()),
    }
}
