//! External machines with a real process. The program is a fake in a private project folder.

use std::fs;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use office_core::ids::MachineId;
use office_core::machine::{Bay, MachineStatus, MachineView};
use office_core::state::{Folders, StateFolder};
use office_harnesses::environment::Environment;
use office_machines::builtin;
use office_machines::{MachineOptions, Machines, TrustStore};
use serde_json::{Value, json};
use tempfile::TempDir;
use tokio::runtime::Handle;

const LIMIT: Duration = Duration::from_secs(10);

struct Office {
    folder: TempDir,
    environment: Environment,
    trust: TrustStore,
    notices: Arc<Mutex<Vec<String>>>,
    machines: Arc<Machines>,
}

fn id() -> MachineId {
    "tests".parse().unwrap()
}

fn config(fields: Value) -> Value {
    let mut machine = json!({"id": "tests", "command": "python3", "args": ["machine.py"]});
    machine
        .as_object_mut()
        .unwrap()
        .extend(fields.as_object().unwrap().clone());
    json!({"version": 1, "machines": [machine]})
}

impl Office {
    fn new(machines: &Value) -> Self {
        let folder = tempfile::tempdir().unwrap();
        for name in ["project/.office", "fake"] {
            fs::create_dir_all(folder.path().join(name)).unwrap();
        }
        fs::write(
            folder.path().join("project/machine.py"),
            include_str!("fixtures/machine.py"),
        )
        .unwrap();
        let mut environment = Environment::default();
        environment.set("PATH", std::env::var_os("PATH").unwrap());
        environment.set("FAKE_STATE", folder.path().join("fake"));
        let trust = trust(&folder);
        let notices = Arc::default();
        let office = Self {
            machines: open(&folder, &environment, &trust, &notices),
            trust,
            folder,
            environment,
            notices,
        };
        office.write(machines);
        office.machines.open();
        office
    }

    fn project(&self) -> PathBuf {
        self.folder.path().join("project")
    }

    fn write(&self, machines: &Value) {
        fs::write(
            self.project().join(".office/machines.json"),
            machines.to_string(),
        )
        .unwrap();
    }

    /// Close the floor and open it again in the same app.
    async fn open_again(&mut self) {
        self.machines.close().await;
        let (trust, notices) = (&self.trust, &self.notices);
        self.machines = open(&self.folder, &self.environment, trust, notices);
        self.machines.open();
    }

    /// Close the app and start it again.
    async fn restart(&mut self) {
        self.trust = trust(&self.folder);
        self.open_again().await;
    }

    fn state(&self) -> StateFolder {
        StateFolder::create(self.folder.path().join("state/clanker-office-v2")).unwrap()
    }

    fn trusted(&self) -> String {
        let data = self.state().read("trusted-machines.json").unwrap();
        String::from_utf8(data.unwrap_or_default()).unwrap()
    }

    /// The user starts the machine. It asks, and no program starts.
    async fn asks_again(&self) {
        let starts = self.starts().len();
        self.machines.refresh(&id()).unwrap();
        self.status(MachineStatus::NeedsApproval).await;
        assert_eq!(self.starts().len(), starts);
    }

    fn view(&self) -> Option<MachineView> {
        self.machines
            .view()
            .machines
            .into_iter()
            .nth(builtin::id::ALL.len())
    }

    async fn until(&self, found: impl Fn(&MachineView) -> bool) -> MachineView {
        let wait = async {
            loop {
                if let Some(view) = self.view().filter(|view| found(view)) {
                    return view;
                }
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        };
        match tokio::time::timeout(LIMIT, wait).await {
            Ok(view) => view,
            Err(_) => panic!("no such state: {:#?}", self.view()),
        }
    }

    async fn status(&self, status: MachineStatus) -> MachineView {
        self.until(|view| view.status == status).await
    }

    async fn failure(&self) -> String {
        match self
            .until(|view| matches!(view.status, MachineStatus::Failed(_)))
            .await
            .status
        {
            MachineStatus::Failed(text) => text,
            _ => unreachable!(),
        }
    }

    /// Approve what the window shows, and wait for the start.
    async fn approve(&self) -> MachineView {
        let view = self.status(MachineStatus::NeedsApproval).await;
        let hash = view.approval.unwrap().hash;
        self.machines.approve(&id(), &hash).unwrap();
        self.until(|view| view.status != MachineStatus::NeedsApproval)
            .await;
        self.until(|view| view.status != MachineStatus::Starting)
            .await
    }

    async fn notice(&self) -> String {
        let wait = async {
            loop {
                if let Some(text) = self.notices.lock().unwrap().pop() {
                    return text;
                }
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        };
        tokio::time::timeout(LIMIT, wait).await.expect("a notice")
    }

    fn starts(&self) -> Vec<Value> {
        fs::read_to_string(self.folder.path().join("fake/starts"))
            .unwrap_or_default()
            .lines()
            .map(|line| serde_json::from_str(line).unwrap())
            .collect()
    }

    async fn test(&self, tool: &str, arguments: &str) -> office_core::machine::MachineCall {
        let count = self.view().unwrap().calls.len();
        self.machines
            .test(&id(), &format!("tests__{tool}"), arguments)
            .unwrap();
        let view = self.until(|view| view.calls.len() > count).await;
        view.calls.last().unwrap().clone()
    }
}

fn trust(folder: &TempDir) -> TrustStore {
    let folder = folder.path();
    TrustStore::new(Folders::new(folder.join("state"), folder.join("config")))
}

fn open(
    folder: &TempDir,
    environment: &Environment,
    trust: &TrustStore,
    notices: &Arc<Mutex<Vec<String>>>,
) -> Arc<Machines> {
    let notices = Arc::clone(notices);
    Arc::new(Machines::new(MachineOptions {
        project: folder.path().join("project"),
        trust: trust.clone(),
        environment: environment.clone(),
        runtime: Handle::current(),
        notify: Arc::new(move |text| notices.lock().unwrap().push(text)),
    }))
}

#[tokio::test]
async fn nothing_starts_without_an_approval() {
    let office = Office::new(&config(json!({
        "name": "Test runner", "env": {"MODE": "fast"}, "secrets": ["SERVICE_TOKEN"], "bay": 3,
    })));
    let view = office.status(MachineStatus::NeedsApproval).await;
    let approval = view.approval.unwrap();
    assert_eq!(
        (view.name.as_str(), view.bay),
        ("Test runner", Bay::try_from(3).ok())
    );
    assert_eq!(
        (approval.command.as_str(), &approval.args, &approval.env),
        (
            "python3",
            &vec!["machine.py".to_owned()],
            &vec![("MODE".to_owned(), "fast".to_owned())]
        )
    );
    assert_eq!(approval.secrets, ["SERVICE_TOKEN"]);
    assert!(approval.files[0].path.ends_with("project/machine.py"));
    assert!(approval.note.unwrap().contains("interpreter") && !approval.changed);
    // A file changes after the window opened: the approval of the old form does nothing.
    let mut text = include_str!("fixtures/machine.py").to_owned();
    text.push_str("# changed\n");
    fs::write(office.project().join("machine.py"), text).unwrap();
    office.machines.approve(&id(), &approval.hash).unwrap();
    let view = office
        .until(|view| {
            view.approval
                .as_ref()
                .is_some_and(|new| new.hash != approval.hash)
        })
        .await;
    assert_eq!(view.status, MachineStatus::NeedsApproval);
    assert!(view.approval.unwrap().changed);
    assert_eq!(
        office.machines.approve(&id(), &approval.hash).unwrap_err(),
        "The command of the machine changed. Read it again before you approve it."
    );
    office.machines.refuse(&id()).unwrap();
    office.status(MachineStatus::Refused).await;
    assert!(office.starts().is_empty());
    office.machines.close().await;
}

#[tokio::test]
async fn an_approval_lasts_until_a_change() {
    let mut office = Office::new(&config(json!({})));
    assert_eq!(office.approve().await.status, MachineStatus::Ready);
    office.open_again().await;
    office.status(MachineStatus::Ready).await;
    assert_eq!(office.starts().len(), 2);
    fs::write(office.project().join("machine.py"), "import sys").unwrap();
    office.open_again().await;
    let view = office.status(MachineStatus::NeedsApproval).await;
    assert!(view.approval.unwrap().changed);
    assert_eq!(office.starts().len(), 2);
    office.machines.close().await;
}

#[tokio::test]
async fn a_revoked_machine_stops_and_asks_again() {
    let mut office = Office::new(&config(json!({})));
    assert_eq!(office.approve().await.status, MachineStatus::Ready);
    office.machines.revoke(&id()).unwrap();
    let view = office.view().unwrap();
    assert_eq!(view.status, MachineStatus::Refused);
    assert!(view.tools.is_empty());
    office.asks_again().await;
    office.restart().await;
    assert!(!office.trusted().contains("tests"));
    let view = office.status(MachineStatus::NeedsApproval).await;
    assert!(!view.approval.unwrap().changed);
    assert_eq!(office.starts().len(), 1);
    office.machines.close().await;
}

#[tokio::test]
async fn tools_have_the_name_of_the_machine() {
    let office = Office::new(&config(json!({})));
    let mut changes = office.machines.tools_changed();
    let view = office.approve().await;
    let names: Vec<_> = view.tools.iter().map(|tool| tool.name.as_str()).collect();
    assert_eq!(names[..2], ["tests__echo", "tests__secret"]);
    assert!(*changes.borrow_and_update() > 0);
    let tools = office.machines.external_tools();
    assert_eq!(tools[0].definition["name"], "tests__echo");
    assert!(tools[0].read_only && !tools[1].read_only);
    assert!(office.machines.find("tests__echo").is_some());
    assert!(office.machines.find("echo").is_none());

    let call = office.test("echo", r#"{"a": 1}"#).await;
    assert_eq!(
        (call.arguments.as_str(), call.result.as_str(), call.failed),
        ("{\n  \"a\": 1\n}", "{\n  \"a\": 1\n}", false)
    );
    let call = office.test("fail", "").await;
    assert_eq!((call.result.as_str(), call.failed), ("It failed.", true));
    let error = office.machines.test(&id(), "tests__echo", "[1]");
    assert_eq!(error.unwrap_err(), "The arguments must be a JSON object.");
    assert!(office.machines.test(&id(), "tests__none", "").is_err());

    office.test("grow", "").await;
    let view = office.until(|view| view.tools.len() == 1).await;
    assert_eq!(view.tools[0].name, "tests__extra");
    assert!(changes.has_changed().unwrap());
    office.machines.close().await;
}

#[tokio::test]
async fn secret_values_stay_hidden() {
    let office = Office::new(&config(json!({"secrets": ["SERVICE_TOKEN"]})));
    assert_eq!(
        office.approve().await.status,
        MachineStatus::Failed(
            "Set the secret variable SERVICE_TOKEN in the window of the machine.".into()
        )
    );
    office
        .machines
        .set_secret(&id(), "SERVICE_TOKEN", Some("top-secret-1".into()))
        .unwrap();
    let view = office.status(MachineStatus::Ready).await;
    assert!(view.secrets[0].is_set);
    let call = office.test("secret", r#"{"x": "top-secret-1"}"#).await;
    assert_eq!(call.result, "The token is [hidden]");
    office.test("exit", "").await;
    let text = office.failure().await;
    assert_eq!(text, "The machine stopped. Fatal: [hidden]");
    assert!(!format!("{:?}", office.machines.view()).contains("top-secret-1"));
    office.machines.close().await;
}

#[tokio::test]
async fn a_failed_machine_starts_again_only_on_request() {
    let office = Office::new(&config(json!({})));
    office.approve().await;
    let call = office.test("exit", "").await;
    assert!(call.failed && call.result == "The machine stopped.");
    assert_eq!(
        office.failure().await,
        "The machine stopped. Fatal: out of paper"
    );
    assert!(office.view().unwrap().tools.is_empty());
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert_eq!(office.starts().len(), 1);
    office.machines.refresh(&id()).unwrap();
    office.status(MachineStatus::Ready).await;
    assert_eq!(office.starts().len(), 2);
    office.machines.close().await;
}

#[tokio::test]
async fn wrong_machines_have_a_clear_error() {
    for (mode, error) in [
        (
            "exit-at-start",
            "The machine stopped. No license".to_owned(),
        ),
        (
            "garbage",
            "The machine sent a line that is not a JSON object.".to_owned(),
        ),
        (
            "long-name",
            format!(
                "The tool name \"tests__{}\" has 67 characters. The limit is 48.",
                "x".repeat(60)
            ),
        ),
        (
            "twice",
            "The machine has two tools with the name \"tests__same\".".to_owned(),
        ),
        (
            "no-schema",
            "The tool \"tests__bare\" has no inputSchema.".to_owned(),
        ),
    ] {
        let office = Office::new(&config(json!({"env": {"FAKE_MODE": mode}})));
        office.approve().await;
        assert_eq!(office.failure().await, error);
        office.machines.close().await;
    }
    let office = Office::new(&config(json!({"command": "no-such-program"})));
    office.approve().await;
    assert_eq!(
        office.failure().await,
        "no-such-program: The program was not found, or it is not executable."
    );
}

#[tokio::test]
async fn the_office_follows_the_machine_file() {
    let office = Office::new(&config(json!({})));
    office.approve().await;
    fs::write(office.project().join(".office/machines.json"), "{").unwrap();
    let wait = async {
        while office.machines.view().problem.is_none() {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    };
    tokio::time::timeout(LIMIT, wait).await.unwrap();
    let problem = office.machines.view().problem.unwrap();
    assert!(problem.starts_with(".office/machines.json: "), "{problem}");
    // The running machine stays.
    assert_eq!(office.view().unwrap().status, MachineStatus::Ready);
    office.write(&json!({"version": 1, "machines": []}));
    let wait = async {
        while office.view().is_some() {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    };
    tokio::time::timeout(LIMIT, wait).await.unwrap();
    assert_eq!(office.machines.view().problem, None);
    office.machines.close().await;
    assert!(office.notices.lock().unwrap().is_empty());
}

/// Another Office writes for a long time, so no answer of the user gets into the files.
const LOCK_FILE: &str = "machines.lock";
/// More than a start with an approval needs.
const PAUSE: Duration = Duration::from_millis(400);

#[tokio::test(flavor = "multi_thread")]
async fn a_revoke_counts_before_it_is_saved() {
    let mut office = Office::new(&config(json!({})));
    assert_eq!(office.approve().await.status, MachineStatus::Ready);
    let slow = office.state().lock(LOCK_FILE).unwrap();
    office.machines.revoke(&id()).unwrap();
    assert!(office.trusted().contains("tests"), "the save waits");
    office.asks_again().await;
    // A new form of the machine with the same program is a new object in the office.
    office.write(&config(json!({"name": "Other name"})));
    let view = office.until(|view| view.name == "Other name").await;
    assert_ne!(view.status, MachineStatus::Ready);
    office.status(MachineStatus::NeedsApproval).await;
    assert_eq!(office.starts().len(), 1);
    drop(slow);
    office.restart().await;
    office.status(MachineStatus::NeedsApproval).await;
    assert_eq!(office.starts().len(), 1);
    office.machines.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_revoke_during_a_start_stops_it() {
    let office = Office::new(&config(json!({})));
    assert_eq!(office.approve().await.status, MachineStatus::Ready);
    for _ in 0..30 {
        // The start reads the files while the user revokes.
        office.machines.refresh(&id()).unwrap();
        office.machines.revoke(&id()).unwrap();
        tokio::time::sleep(Duration::from_millis(5)).await;
        assert_eq!(office.view().unwrap().status, MachineStatus::Refused);
        office.asks_again().await;
        office.approve().await;
        office.status(MachineStatus::Ready).await;
    }
    office.machines.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_failed_revoke_has_a_message_and_stays_refused() {
    let mut office = Office::new(&config(json!({})));
    assert_eq!(office.approve().await.status, MachineStatus::Ready);
    // A folder in the place of the lock file fails each change, but the approval stays readable.
    let lock = office
        .folder
        .path()
        .join("state/clanker-office-v2")
        .join(LOCK_FILE);
    fs::remove_file(&lock).unwrap();
    fs::create_dir(&lock).unwrap();
    office.machines.revoke(&id()).unwrap();
    let notice = office.notice().await;
    assert!(
        notice.starts_with("Could not remove the saved approval of the machine \"tests\"."),
        "{notice}"
    );
    assert!(office.trusted().contains("tests"));
    assert_eq!(office.view().unwrap().status, MachineStatus::Refused);
    office.asks_again().await;
    // The floor closes and opens in the same app.
    office.open_again().await;
    office.status(MachineStatus::NeedsApproval).await;
    assert_eq!(office.starts().len(), 1);

    // The user can approve it again as soon as the files work.
    fs::remove_dir(&lock).unwrap();
    assert_eq!(office.approve().await.status, MachineStatus::Ready);
    office.machines.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn the_last_answer_of_the_user_counts() {
    for revokes in [false, true] {
        let mut office = Office::new(&config(json!({})));
        let view = office.status(MachineStatus::NeedsApproval).await;
        let hash = view.approval.unwrap().hash;
        let slow = office.state().lock(LOCK_FILE).unwrap();
        office.machines.approve(&id(), &hash).unwrap();
        tokio::time::sleep(PAUSE).await;
        if revokes {
            office.machines.revoke(&id()).unwrap();
        } else {
            office.machines.refuse(&id()).unwrap();
        }
        drop(slow);
        tokio::time::sleep(PAUSE).await;
        assert_eq!(office.view().unwrap().status, MachineStatus::Refused);
        office.restart().await;
        office.status(MachineStatus::NeedsApproval).await;
        assert!(office.starts().is_empty(), "revokes: {revokes}");

        // The other order: a new approval after a revoke that is still not saved.
        let slow = office.state().lock(LOCK_FILE).unwrap();
        office.machines.revoke(&id()).unwrap();
        office.machines.approve(&id(), &hash).unwrap();
        drop(slow);
        office.status(MachineStatus::Ready).await;
        office.restart().await;
        office.status(MachineStatus::Ready).await;
        office.machines.close().await;
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_secret_does_not_start_a_refused_machine() {
    let office = Office::new(&config(json!({"secrets": ["SERVICE_TOKEN"]})));
    office.approve().await;
    let slow = office.state().lock(LOCK_FILE).unwrap();
    let set = |value: &str| {
        let value = Some(value.to_owned());
        office.machines.set_secret(&id(), "SERVICE_TOKEN", value)
    };
    // The jobs keep their order on any number of threads.
    for i in 0..20 {
        set(&format!("top-secret-{i}")).unwrap();
    }
    office.machines.revoke(&id()).unwrap();
    assert!(office.trusted().contains("tests"), "the saves wait");
    drop(slow);
    // The revoke is the last job. All secrets are saved before it.
    office.until(|_| !office.trusted().contains("tests")).await;
    let saved = office.state().read("machine-secrets.json").unwrap();
    let saved = String::from_utf8(saved.unwrap()).unwrap();
    assert!(saved.contains("top-secret-19"), "{saved}");
    // A wrong start needs a moment.
    tokio::time::sleep(PAUSE).await;
    assert_eq!(office.view().unwrap().status, MachineStatus::Refused);
    assert!(office.starts().is_empty());
    office.machines.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn no_answer_starts_a_machine_of_a_closed_floor() {
    let office = Office::new(&config(json!({})));
    let view = office.status(MachineStatus::NeedsApproval).await;
    let slow = office.state().lock(LOCK_FILE).unwrap();
    let hash = view.approval.unwrap().hash;
    office.machines.approve(&id(), &hash).unwrap();
    let machines = Arc::clone(&office.machines);
    let closing = tokio::spawn(async move { machines.close().await });
    tokio::time::sleep(PAUSE).await;
    assert!(!closing.is_finished(), "the end waits for the save");
    drop(slow);
    closing.await.unwrap();
    assert!(office.trusted().contains("tests"));
    tokio::time::sleep(PAUSE).await;
    assert!(office.starts().is_empty());
}
