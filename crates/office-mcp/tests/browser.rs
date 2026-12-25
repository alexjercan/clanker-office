//! Browser review with the real native host. All folders are private.

use std::fs;
use std::path::PathBuf;
use std::process::Stdio;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use office_core::ids::{AgentId, FloorId};
use office_core::state::{Folders, StateFolder};
use office_mcp::browser::bridge::{
    Bridge, BridgeOptions, Delivery, ReviewAgent, ReviewFloor, ReviewHost,
};
use office_mcp::browser::install::BrowserFolders;
use office_mcp::browser::{CHROMIUM_ORIGIN, FIREFOX_ID};
use serde_json::{Value, json};
use tempfile::TempDir;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::process::{Child, ChildStdin, ChildStdout, Command};

const LIMIT: Duration = Duration::from_secs(10);
const HOST: &str = env!("CARGO_BIN_EXE_clanker-browser-host");
const WORKSPACE: u32 = 0x4000_0001;
const PROJECT: &str = "/work/shop";

struct FakeHost {
    captures: PathBuf,
    delivery: Mutex<Delivery>,
    prompts: Mutex<Vec<(u32, String)>>,
}

impl ReviewHost for FakeHost {
    fn floors(&self) -> Vec<ReviewFloor> {
        let agent = |id, name: &str, running| ReviewAgent {
            id: AgentId::new(id).unwrap(),
            name: name.to_owned(),
            running,
        };
        vec![ReviewFloor {
            id: FloorId::FIRST,
            path: PROJECT.into(),
            agents: vec![agent(1, "Ada", true), agent(2, "Bob", false)],
        }]
    }

    fn save_capture(&self, _: FloorId, name: &str, data: &[u8]) -> Result<PathBuf, String> {
        let path = self.captures.join(name);
        fs::write(&path, data).map_err(|error| error.to_string())?;
        Ok(path)
    }

    fn deliver(&self, _: FloorId, agent: AgentId, prompt: &str, _: bool) -> Delivery {
        let state = *self.delivery.lock().unwrap();
        if state == Delivery::Sent {
            self.prompts
                .lock()
                .unwrap()
                .push((agent.get(), prompt.to_owned()));
        }
        state
    }
}

struct App {
    folder: TempDir,
    folders: Folders,
    host: Arc<FakeHost>,
}

impl App {
    fn new() -> Self {
        let folder = tempfile::tempdir().unwrap();
        fs::create_dir_all(folder.path().join("config/chromium")).unwrap();
        Self {
            folders: Folders::new(folder.path().join("state"), folder.path().join("config")),
            host: Arc::new(FakeHost {
                captures: folder.path().to_owned(),
                delivery: Mutex::new(Delivery::Waiting),
                prompts: Mutex::default(),
            }),
            folder,
        }
    }

    fn start(&self) -> Bridge {
        let place = |name: &str| self.folder.path().join(name);
        Bridge::start(BridgeOptions {
            folders: self.folders.clone(),
            browsers: Some(BrowserFolders {
                home: place("home"),
                config: place("config"),
                data: place("data"),
                host_program: HOST.into(),
                extension: concat!(env!("CARGO_MANIFEST_DIR"), "/../../extension").into(),
            }),
            host: Arc::<FakeHost>::clone(&self.host),
            notify: Arc::new(|text| panic!("{text}")),
        })
    }

    fn set(&self, delivery: Delivery) {
        *self.host.delivery.lock().unwrap() = delivery;
    }

    fn browser(&self, arguments: &[&str]) -> Browser {
        let mut child = Command::new(HOST)
            .args(arguments)
            .env_clear()
            .env("HOME", self.folder.path().join("home"))
            .env("XDG_STATE_HOME", self.folder.path().join("state"))
            .env("XDG_CONFIG_HOME", self.folder.path().join("config"))
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .kill_on_drop(true)
            .spawn()
            .unwrap();
        Browser {
            input: child.stdin.take(),
            output: child.stdout.take().unwrap(),
            child,
        }
    }
}

struct Browser {
    child: Child,
    input: Option<ChildStdin>,
    output: ChildStdout,
}

impl Browser {
    async fn send(&mut self, message: &Value) {
        let text = message.to_string();
        let input = self.input.as_mut().unwrap();
        let length = u32::try_from(text.len()).unwrap();
        input.write_all(&length.to_le_bytes()).await.unwrap();
        input.write_all(text.as_bytes()).await.unwrap();
        input.flush().await.unwrap();
    }

    /// `None` after the end.
    async fn next(&mut self) -> Option<Value> {
        let read = async {
            let length = self.output.read_u32_le().await.ok()?;
            let mut data = vec![0; length as usize];
            self.output.read_exact(&mut data).await.ok()?;
            serde_json::from_slice(&data).ok()
        };
        tokio::time::timeout(LIMIT, read).await.expect("too slow")
    }

    async fn status(&mut self) -> (String, String) {
        let message = self.next().await.unwrap();
        assert_eq!(message["type"], "status");
        let text = |key: &str| message[key].as_str().unwrap_or_default().to_owned();
        (text("status"), text("error"))
    }
}

async fn claimed(bridge: &Bridge) {
    let wait = async {
        while bridge.issue().is_some() {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    };
    tokio::time::timeout(LIMIT, wait).await.expect("no claim");
}

fn nonce(number: u32) -> String {
    format!("00000000-0000-0000-0000-{number:012}")
}

fn comment(number: u32) -> Value {
    json!({
        "type": "send", "nonce": nonce(number), "workspace": WORKSPACE, "path": PROJECT, "agent": 1,
        "prompt": format!("Comment {number}"), "url": "https://example.com/", "title": "Shop",
        "target": {"kind": "element", "selector": "button", "label": "Buy"},
    })
}

fn state(text: &str) -> (String, String) {
    (text.to_owned(), String::new())
}

#[tokio::test]
async fn a_comment_reaches_the_agent_one_time() {
    let app = App::new();
    let bridge = app.start();
    claimed(&bridge).await;
    let mut browser = app.browser(&[CHROMIUM_ORIGIN]);
    browser.send(&json!({"type": "agents"})).await;
    assert_eq!(
        browser.next().await.unwrap(),
        json!({"type": "agents", "app": "Office", "workspaces": [{
            "id": WORKSPACE, "path": PROJECT, "agents": [
                {"id": 1, "name": "Ada", "running": true}, {"id": 2, "name": "Bob", "running": false},
            ],
        }]})
    );

    let mut message = comment(1);
    // This is only the signature of an image, and one byte.
    message["image"] = json!("data:image/png;base64,iVBORw0KGgoA");
    browser.send(&message).await;
    assert_eq!(browser.status().await, state("waiting"));
    app.set(Delivery::Question);
    assert_eq!(browser.status().await, state("question"));
    app.set(Delivery::Sending);
    assert_eq!(browser.status().await, state("sending"));
    app.set(Delivery::Sent);
    assert_eq!(browser.status().await, state("sent"));
    let capture = app.folder.path().join(format!("browser-{}.png", nonce(1)));
    assert_eq!(fs::read(&capture).unwrap(), b"\x89PNG\r\n\x1a\n\0");
    let prompts = app.host.prompts.lock().unwrap().clone();
    assert_eq!(prompts.len(), 1);
    assert!(prompts[0].1.contains(&capture.display().to_string()));
    assert!(prompts[0].1.ends_with("Element text:\n> Buy\n"));

    // The browser lost the answer and sends the comment again, on a new connection.
    drop(browser);
    let mut browser = app.browser(&["/some/manifest.json", FIREFOX_ID]);
    browser.send(&message).await;
    assert_eq!(browser.status().await, state("sent"));
    tokio::time::sleep(Duration::from_millis(250)).await;
    assert_eq!(app.host.prompts.lock().unwrap().len(), 1);
}

#[tokio::test]
async fn refused_comments_have_a_reason() {
    let app = App::new();
    let bridge = app.start();
    claimed(&bridge).await;
    let mut browser = app.browser(&[CHROMIUM_ORIGIN]);
    let refused = [
        (
            "agent",
            json!(9),
            "The pinned agent is not in the connected app. Choose an agent for this tab again.",
        ),
        (
            "workspace",
            json!(1),
            "The pinned agent is not in the connected app. Choose an agent for this tab again.",
        ),
        (
            "path",
            json!("/other"),
            "The pinned agent is not in the connected app. Choose an agent for this tab again.",
        ),
        ("target", json!("button"), "The app rejected the request."),
        ("prompt", json!(""), "The app rejected the request."),
        (
            "image",
            json!("data:image/png;base64,R0lG"),
            "The app could not save the screenshot.",
        ),
    ];
    for (number, (field, value, error)) in (10..).zip(refused) {
        let mut message = comment(number);
        message[field] = value;
        browser.send(&message).await;
        let expected = ("failed".to_owned(), error.to_owned());
        assert_eq!(browser.status().await, expected, "{field}");
    }
    app.set(Delivery::Failed);
    let mut message = comment(2);
    message["agent"] = json!(2);
    browser.send(&message).await;
    assert_eq!(browser.status().await, state("waiting"));
    assert_eq!(browser.status().await.1, "The pinned agent is not running.");
    // Something that the extension never sends closes the connection.
    browser.send(&json!({"type": "send", "nonce": "x"})).await;
    assert_eq!(browser.next().await, None);
    assert!(browser.child.wait().await.unwrap().success());
}

#[tokio::test]
async fn comments_keep_their_order() {
    let app = App::new();
    let bridge = app.start();
    claimed(&bridge).await;
    let mut browser = app.browser(&[CHROMIUM_ORIGIN]);
    for number in 1..=5 {
        browser.send(&comment(number)).await;
        assert_eq!(browser.status().await, state("waiting"));
    }
    app.set(Delivery::Sent);
    for _ in 1..=5 {
        assert_eq!(browser.status().await, state("sent"));
    }
    let prompts = app.host.prompts.lock().unwrap().clone();
    for (number, (_, prompt)) in (1..).zip(&prompts) {
        assert!(prompt.contains(&format!("\nComment {number}\n")));
    }
}

#[tokio::test]
async fn only_one_app_has_the_connection() {
    let app = App::new();
    let mut browser = app.browser(&[CHROMIUM_ORIGIN]);
    let error = browser.next().await.unwrap();
    assert_eq!(
        error["error"],
        "Clanker and the Office are not running. Start one of them and try again."
    );
    assert_eq!(browser.child.wait().await.unwrap().code(), Some(1));
    let mut browser = app.browser(&["chrome-extension://other/"]);
    assert_eq!(
        browser.next().await.unwrap()["error"],
        "This host accepts only the Clanker Review extension."
    );

    let first = app.start();
    claimed(&first).await;
    let second = app.start();
    tokio::time::sleep(Duration::from_millis(100)).await;
    assert_eq!(second.issue(), Some("Another app has browser review."));
    drop(first);
    claimed(&second).await;
}

#[tokio::test]
async fn a_client_without_the_token_gets_nothing() {
    let app = App::new();
    let bridge = app.start();
    claimed(&bridge).await;
    let folder = StateFolder::open(app.folders.clanker()).unwrap().unwrap();
    let data = folder.read("browser.json").unwrap().unwrap();
    let mut address: Value = serde_json::from_slice(&data).unwrap();
    assert_eq!(address["token"].as_str().unwrap().len(), 48);
    address["token"] = json!("0".repeat(48));
    folder
        .replace("browser.json", address.to_string().as_bytes())
        .unwrap();
    let mut browser = app.browser(&[CHROMIUM_ORIGIN]);
    browser.send(&json!({"type": "agents"})).await;
    assert_eq!(browser.next().await, None);
}
