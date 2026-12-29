//! Browser review with the real native host. All folders are private.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use office_core::api::DictationEvent;
use office_core::ids::{FloorId, TicketId};
use office_core::printer::FileData;
use office_core::state::{Folders, StateFolder, sha256_hex};
use office_core::ticket::{AttachmentData, GameReport, TicketForm, TicketSource};
use office_mcp::browser::bridge::{
    Bridge, BridgeOptions, Recording, ReviewFloor, ReviewHost, Speech,
};
use office_mcp::browser::install::BrowserFolders;
use office_mcp::browser::{CHROMIUM_ORIGIN, FIREFOX_ID, HOST_NAME};
use serde_json::{Value, json};
use tempfile::TempDir;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;
use tokio::process::{Child, ChildStdin, ChildStdout, Command};
use tokio::sync::mpsc;

const LIMIT: Duration = Duration::from_secs(10);
const HOST: &str = env!("CARGO_BIN_EXE_clanker-office-design-host");
const EXTENSION: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../../extension");
const FLOOR: u32 = 1;
/// Windows browsers give this after the origin.
const PARENT_WINDOW: &str = "--parent-window=0";
const PROJECT: &str = "/work/shop";

#[derive(Default)]
struct FakeHost {
    /// The second project.
    second: Mutex<String>,
    error: Mutex<Option<String>>,
    has_no_microphone: Mutex<bool>,
    /// The place in the list gives the ID.
    tickets: Mutex<Vec<(FloorId, TicketForm, TicketSource)>>,
}

impl ReviewHost for FakeHost {
    fn floors(&self) -> Vec<ReviewFloor> {
        let second = PathBuf::from(&*self.second.lock().unwrap());
        let floor = |id, path| ReviewFloor {
            id: FloorId::new(id).unwrap(),
            path,
        };
        vec![floor(FLOOR, PROJECT.into()), floor(2, second)]
    }

    fn create_ticket(
        &self,
        floor: FloorId,
        form: TicketForm,
        source: TicketSource,
        _: office_core::ticket::TicketOrigin,
    ) -> Result<TicketId, String> {
        if let Some(error) = self.error.lock().unwrap().clone() {
            return Err(error);
        }
        let mut tickets = self.tickets.lock().unwrap();
        let known = tickets.iter().position(|(id, _, old)| {
            *id == floor && old.source == source.source && old.nonce() == source.nonce()
        });
        let index = known.unwrap_or_else(|| {
            tickets.push((floor, form, source));
            tickets.len() - 1
        });
        Ok(TicketId::new(index as u32 + 1).unwrap())
    }

    fn push_todo(
        &self,
        _: FloorId,
        _: String,
        _: office_core::todo::TodoFields,
        _: Option<office_core::ids::TodoId>,
        _: office_mcp::browser::push::TodoFiles,
    ) -> Result<office_core::ids::TodoId, String> {
        Ok(office_core::ids::TodoId::FIRST)
    }

    fn push_file(
        &self,
        _: FloorId,
        _: String,
        _: office_core::printer::NewFile,
        _: String,
        _: bool,
    ) -> Result<office_core::ids::FileId, String> {
        Ok(office_core::ids::FileId::FIRST)
    }

    fn action(
        &self,
        floor: FloorId,
        action: office_mcp::browser::push::Action,
    ) -> Result<Value, String> {
        use office_mcp::browser::push::{Action, Control};
        match action {
            Action::Control(Control::CommandCreate { form }) => {
                Ok(json!({"command": floor, "name": form.name}))
            }
            Action::Control(Control::MachineCalls { .. }) => {
                // NUL expands to six bytes in JSON, so the encoded reply exceeds 12 MiB.
                Ok(json!({"calls": ["\0".repeat((2 << 20) + 1)]}))
            }
            Action::Control(Control::MachineList) => Ok(json!({"machines": []})),
            Action::Control(Control::AgentList) => Ok(json!({"agents": []})),
            _ => Err("No action handler in the browser fixture.".into()),
        }
    }

    fn settings(&self, action: office_mcp::browser::push::Control) -> Result<Value, String> {
        use office_mcp::browser::push::Control;
        match action {
            Control::SettingsSet { theme, sounds } => Ok(json!({"theme": theme, "sounds": sounds})),
            _ => Err("No settings handler in the browser fixture.".into()),
        }
    }

    /// The first word comes at once, and the last one after the end of the recording.
    fn start_speech(&self) -> Result<Speech, String> {
        if *self.has_no_microphone.lock().unwrap() {
            return Err("No microphone.".to_owned());
        }
        let (sender, events) = mpsc::unbounded_channel();
        sender.send(DictationEvent::Text("The".to_owned())).unwrap();
        Ok(Speech {
            recording: Box::new(FakeRecording(Mutex::new(Some(sender)))),
            events,
        })
    }
}

struct FakeRecording(Mutex<Option<mpsc::UnboundedSender<DictationEvent>>>);

impl Recording for FakeRecording {
    fn stop(&self) {
        if let Some(sender) = self.0.lock().unwrap().take() {
            let _ = sender.send(DictationEvent::Text("door.".to_owned()));
        }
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
        Self {
            folders: Folders::new(folder.path().join("state"), folder.path().join("config")),
            host: Arc::new(FakeHost {
                second: Mutex::new("/work/blog".to_owned()),
                ..FakeHost::default()
            }),
            folder,
        }
    }

    fn browsers(&self) -> BrowserFolders {
        BrowserFolders::below(self.folder.path(), HOST.into(), EXTENSION.into())
    }

    fn start(&self) -> Bridge {
        Bridge::start(BridgeOptions {
            folders: self.folders.clone(),
            browsers: Some(self.browsers()),
            host: Arc::<FakeHost>::clone(&self.host),
            notify: Arc::new(|text| panic!("{text}")),
        })
    }

    fn browser(&self, arguments: &[&str]) -> Browser {
        let mut child = Command::new(HOST)
            .args(arguments)
            .env("HOME", self.folder.path().join("home"))
            .env("XDG_STATE_HOME", self.folder.path().join("state"))
            .env("XDG_CONFIG_HOME", self.folder.path().join("config"))
            .env("LOCALAPPDATA", self.folder.path().join("state"))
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
        self.send_text(&message.to_string()).await;
    }

    async fn send_text(&mut self, text: &str) {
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

    /// The number of the ticket, or the error.
    async fn result(&mut self) -> Result<u64, String> {
        let message = self.next().await.unwrap();
        assert_eq!(message["type"], "status");
        match message["status"].as_str().unwrap() {
            "created" => Ok(message["ticket"].as_u64().unwrap()),
            "failed" => Err(message["error"].as_str().unwrap().to_owned()),
            status => panic!("{status}"),
        }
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
        "type": "browser.send", "nonce": nonce(number), "floor": FLOOR, "path": PROJECT,
        "prompt": format!("Comment {number}"), "url": "https://example.com/", "title": "Shop",
        "target": {"selector": "button", "text": "Buy", "html": "<button>Buy</button>", "html_length": 20},
    })
}

fn batch(number: u32) -> Value {
    let item = comment(number);
    json!({
        "type": "browser.batch", "nonce": nonce(number), "floor": FLOOR.to_string(), "path": PROJECT,
        "items": [{"prompt": item["prompt"], "url": item["url"],
                   "title": item["title"], "target": item["target"]}],
    })
}

#[tokio::test]
async fn browser_batches_make_one_ticket_and_share_comment_retry_identity() {
    const PNG: &str = "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAIAAACQd1PeAAAADElEQVR4nGNgYGAAAAAEAAH2FzhVAAAAAElFTkSuQmCC";
    let app = App::new();
    let bridge = app.start();
    claimed(&bridge).await;
    let mut browser = app.browser(&[CHROMIUM_ORIGIN, PARENT_WINDOW]);
    browser.send(&batch(1)).await;
    assert_eq!(browser.result().await, Ok(1));

    let mut header = batch(2);
    header["floor"] = json!(FLOOR);
    header["title"] = json!(" Shop feedback ");
    header["prompt"] = json!("Overall shop feedback");
    header["items"][0]["screenshot"] = json!("first.png");
    let mut second = header["items"][0].clone();
    second["url"] = json!("https://example.com/cart");
    second["prompt"] = json!("Cart feedback");
    second["screenshot"] = json!("second.png");
    header["items"][0].as_object_mut().unwrap().remove("prompt");
    header["items"].as_array_mut().unwrap().push(second);
    header["files"] = json!(["first.png", "second.png"]);
    for _ in 0..2 {
        browser.send(&header).await;
        browser
            .send(&json!({
                "type": "ticket.create", "nonce": nonce(3), "path": PROJECT,
                "title": "The door is red", "body": "The door is red", "source": "Game", "files": [],
            }))
            .await;
        assert_eq!(
            browser.result().await,
            Err("The app rejected the request.".to_owned())
        );
        for name in ["first.png", "second.png"] {
            browser
                .send(&json!({"type": "ticket.file", "nonce": nonce(2), "name": name, "data": PNG}))
                .await;
        }
        assert_eq!(browser.result().await, Ok(2));
    }
    browser.send(&comment(2)).await;
    assert_eq!(browser.result().await, Ok(2));
    let tickets = app.host.tickets.lock().unwrap();
    assert_eq!(tickets.len(), 2);
    let (_, form, source) = &tickets[1];
    assert_eq!(source.url.as_deref(), Some("https://example.com/"));
    assert!(
        source
            .fields
            .contains(&("Element".into(), "2 elements".into()))
    );
    assert_eq!(form.title, "Shop feedback");
    assert!(
        form.body
            .starts_with("Overall shop feedback\n\n## Element #1")
    );
    assert!(form.body.contains("URL: https://example.com/cart"));
    assert!(form.body.contains("![second.png](attachment:second.png)"));
    assert!(form.body.find("## Element #1").unwrap() < form.body.find("Cart feedback").unwrap());
    assert_eq!(
        form.attach
            .iter()
            .map(|file| file.name.as_str())
            .collect::<Vec<_>>(),
        ["first.png", "second.png"]
    );
}

#[tokio::test]
async fn a_browser_batch_can_submit_an_overall_prompt_without_elements() {
    let app = App::new();
    let bridge = app.start();
    claimed(&bridge).await;
    let mut browser = app.browser(&[CHROMIUM_ORIGIN, PARENT_WINDOW]);
    browser
        .send(&json!({
            "type": "browser.batch", "nonce": nonce(1), "floor": FLOOR, "path": PROJECT,
            "prompt": "The page is hard to read", "url": "https://example.com/",
            "page_title": "Shop", "items": [],
        }))
        .await;
    assert_eq!(browser.result().await, Ok(1));
    let tickets = app.host.tickets.lock().unwrap();
    let (_, form, source) = &tickets[0];
    assert_eq!(form.body, "The page is hard to read");
    assert!(form.attach.is_empty());
    assert!(source.fields.contains(&("Page".into(), "Shop".into())));
}

#[tokio::test]
async fn browser_batches_refuse_invalid_headers_and_file_frames() {
    let app = App::new();
    let bridge = app.start();
    claimed(&bridge).await;
    let mut browser = app.browser(&[CHROMIUM_ORIGIN, PARENT_WINDOW]);
    let mut header = batch(1);
    header["path"] = json!("/closed");
    browser.send(&header).await;
    assert!(browser.result().await.unwrap_err().contains("is not open"));
    header = batch(1);
    header["items"][0]["prompt"] = json!(" ");
    browser.send(&header).await;
    assert!(browser.result().await.is_err());
    header = batch(1);
    header["files"] = json!(["shot.png"]);
    for (name, reason) in [
        ("other.png", "The app rejected the request."),
        ("shot.png", "A picture of the report is not a PNG image."),
    ] {
        browser.send(&header).await;
        browser
            .send(&json!({"type": "ticket.file", "nonce": nonce(1), "name": name, "data": "YQ=="}))
            .await;
        assert_eq!(browser.result().await, Err(reason.to_owned()));
    }
    assert!(app.host.tickets.lock().unwrap().is_empty());
}

#[tokio::test]
async fn a_comment_makes_one_ticket() {
    let app = App::new();
    let bridge = app.start();
    claimed(&bridge).await;
    let mut browser = app.browser(&[CHROMIUM_ORIGIN, PARENT_WINDOW]);
    browser.send(&json!({"type": "floors.list"})).await;
    assert_eq!(
        browser.next().await.unwrap(),
        json!({"type": "floors.list", "floors": [
            {"id": FLOOR, "path": PROJECT, "name": "shop"},
            {"id": 2, "path": "/work/blog", "name": "blog"},
        ]})
    );

    let mut message = comment(1);
    // The user has no limit for the text.
    message["prompt"] = json!("a".repeat(100_000));
    // This is only the signature of an image, and one byte.
    message["image"] = json!(
        "data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAIAAACQd1PeAAAADElEQVR4nGNgYGAAAAAEAAH2FzhVAAAAAElFTkSuQmCC"
    );
    browser.send(&message).await;
    let created = json!({"type": "status", "nonce": nonce(1), "status": "created", "ticket": 1, "office": "shop"});
    assert_eq!(browser.next().await.unwrap(), created);
    {
        let tickets = app.host.tickets.lock().unwrap();
        let (floor, form, source) = &tickets[0];
        assert_eq!(floor.get(), FLOOR);
        let body = "\n\n![screenshot.png](attachment:screenshot.png)\n\n> Buy\n\n```html\n<button>Buy</button>\n```";
        assert_eq!(form.body, "a".repeat(100_000) + body);
        let image = AttachmentData::New(FileData::Bytes(STANDARD.decode("iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAIAAACQd1PeAAAADElEQVR4nGNgYGAAAAAEAAH2FzhVAAAAAElFTkSuQmCC").unwrap()));
        assert_eq!(form.attach[0].data, image);
        assert!(source.fields.contains(&("Page".into(), "Shop".into())));
    }

    // The browser lost the answer and sends the comment again, on a new connection.
    drop(browser);
    let mut browser = app.browser(&["/some/manifest.json", FIREFOX_ID]);
    browser.send(&message).await;
    assert_eq!(browser.next().await.unwrap(), created);
    let mut other = comment(2);
    other["floor"] = json!(2);
    other["path"] = json!("/work/blog");
    browser.send(&other).await;
    assert_eq!(browser.next().await.unwrap()["office"], "blog");
    let tickets = app.host.tickets.lock().unwrap();
    assert_eq!(tickets.len(), 2);
    assert_eq!(tickets[1].0.get(), 2);
}

#[tokio::test]
async fn refused_comments_have_a_reason() {
    let app = App::new();
    let bridge = app.start();
    claimed(&bridge).await;
    let mut browser = app.browser(&[CHROMIUM_ORIGIN, PARENT_WINDOW]);
    let closed = "The office of this tab is not open. Open it, or choose another office.";
    let invalid = "The app rejected the request.";
    let refused = [
        ("floor", json!(9), closed),
        ("floor", json!(2), closed),
        ("path", json!("/other"), closed),
        ("floor", json!("1"), invalid),
        ("target", json!("button"), invalid),
        ("prompt", json!(""), invalid),
        ("image", json!(4), invalid),
        (
            "image",
            json!("data:image/png;base64,R0lG"),
            "The screenshot is not a PNG image.",
        ),
    ];
    for (number, (field, value, error)) in (10..).zip(refused) {
        let mut message = comment(number);
        message[field] = value;
        browser.send(&message).await;
        assert_eq!(browser.result().await, Err(error.to_owned()), "{field}");
    }
    let error = "Could not save the tickets.";
    *app.host.error.lock().unwrap() = Some(error.to_owned());
    browser.send(&comment(2)).await;
    assert_eq!(browser.result().await, Err(error.to_owned()));
    *app.host.error.lock().unwrap() = None;
    browser.send(&comment(2)).await;
    assert_eq!(browser.result().await, Ok(1));

    // The extension of an earlier version stays in the browser until the user reloads it.
    browser.send(&json!({"type": "agents"})).await;
    assert_eq!(
        browser.next().await.unwrap(),
        json!({"type": "error",
            "error": "This extension does not fit the app. Reload the extension in the browser."})
    );
    // Something that the extension never sends closes the connection.
    browser
        .send(&json!({"type": "browser.send", "nonce": "x"}))
        .await;
    assert_eq!(browser.next().await, None);
    assert!(browser.child.wait().await.unwrap().success());
}

#[tokio::test]
async fn only_one_app_has_the_connection() {
    let app = App::new();
    let mut browser = app.browser(&[CHROMIUM_ORIGIN, PARENT_WINDOW]);
    let error = browser.next().await.unwrap();
    assert_eq!(
        error["error"],
        "The Office is not running. Start it and try again."
    );
    assert_eq!(browser.child.wait().await.unwrap().code(), Some(1));
    let mut browser = app.browser(&["chrome-extension://other/", PARENT_WINDOW]);
    assert_eq!(
        browser.next().await.unwrap()["error"],
        "This host accepts only the Clanker Office Design extension."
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
    let folder = StateFolder::open(app.folders.app()).unwrap().unwrap();
    let data = folder.read("bridge.json").unwrap().unwrap();
    let mut address: Value = serde_json::from_slice(&data).unwrap();
    assert_eq!(address["token"].as_str().unwrap().len(), 48);
    address["token"] = json!("0".repeat(48));
    folder
        .replace("bridge.json", address.to_string().as_bytes())
        .unwrap();
    let mut browser = app.browser(&[CHROMIUM_ORIGIN, PARENT_WINDOW]);
    browser.send(&json!({"type": "floors.list"})).await;
    assert_eq!(browser.next().await, None);
}

/// A game connects without the host of the browser.
struct Game(TcpStream);

impl Game {
    async fn connect(app: &App) -> Self {
        let folder = StateFolder::open(app.folders.app()).unwrap().unwrap();
        let data = folder.read("bridge.json").unwrap().unwrap();
        let address: Value = serde_json::from_slice(&data).unwrap();
        let port = u16::try_from(address["port"].as_u64().unwrap()).unwrap();
        let mut game = Self(TcpStream::connect(("127.0.0.1", port)).await.unwrap());
        game.send(&json!({"type": "hello", "token": address["token"]}))
            .await;
        game
    }

    async fn send(&mut self, message: &Value) {
        let text = message.to_string();
        let length = u32::try_from(text.len()).unwrap();
        self.0.write_all(&length.to_le_bytes()).await.unwrap();
        self.0.write_all(text.as_bytes()).await.unwrap();
    }

    async fn next(&mut self) -> Value {
        let read = async {
            let length = self.0.read_u32_le().await.unwrap();
            let mut data = vec![0; length as usize];
            self.0.read_exact(&mut data).await.unwrap();
            serde_json::from_slice(&data).unwrap()
        };
        tokio::time::timeout(LIMIT, read).await.expect("too slow")
    }

    async fn report(&mut self, number: u32, path: &str) -> Value {
        self.send(&json!({
            "type": "ticket.create", "nonce": nonce(number), "path": path, "title": "The door is red", "body": "The door is red",
            "source": "Game", "fields": [["Game", "Game 1.0"], ["Scene", "First level"]],
            "files": ["screenshot.png", "log.txt"],
        }))
        .await;
        for (name, data) in [
            (
                "screenshot.png",
                "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAIAAACQd1PeAAAADElEQVR4nGNgYGAAAAAEAAH2FzhVAAAAAElFTkSuQmCC",
            ),
            ("log.txt", "YQ=="),
        ] {
            self.send(
                &json!({"type": "ticket.file", "nonce": nonce(number), "name": name, "data": data}),
            )
            .await;
        }
        self.next().await
    }
}

#[tokio::test]
async fn a_game_makes_a_ticket_in_the_office_of_its_folder() {
    let app = App::new();
    // The user has no browser.
    let bridge = Bridge::start(BridgeOptions {
        folders: app.folders.clone(),
        browsers: None,
        host: Arc::<FakeHost>::clone(&app.host),
        notify: Arc::new(|text| panic!("{text}")),
    });
    let state = app.folders.app().join("bridge.json");
    let wait = async {
        while !state.exists() {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    };
    tokio::time::timeout(LIMIT, wait).await.expect("no claim");

    let mut game = Game::connect(&app).await;
    let closed = json!({"type": "status", "nonce": nonce(1), "status": "closed"});
    assert_eq!(game.report(1, "/work/other").await, closed);
    assert!(app.host.tickets.lock().unwrap().is_empty());

    let created = json!({"type": "status", "nonce": nonce(1), "status": "created", "ticket": 1, "office": "blog"});
    assert_eq!(game.report(1, "/work/blog").await, created);
    // The game lost the answer and sends the report again, on a new connection.
    let mut game = Game::connect(&app).await;
    assert_eq!(game.report(1, "/work/blog").await, created);
    {
        let tickets = app.host.tickets.lock().unwrap();
        assert_eq!(tickets.len(), 1);
        let (floor, form, source) = &tickets[0];
        assert_eq!(floor.get(), 2);
        assert_eq!(form.attach.len(), 2);
        let expected = GameReport {
            nonce: nonce(1),
            game: "Game 1.0".to_owned(),
            scene: Some("First level".to_owned()),
        };
        assert_eq!(*source, TicketSource::game(expected));
    }

    // Both the bad header and the file without a pending report get a failure.
    game.send(&json!({"type": "ticket.create", "nonce": nonce(2), "files": ["log.txt"]}))
        .await;
    game.send(&json!({"type": "ticket.file", "nonce": nonce(2), "name": "log.txt", "data": ""}))
        .await;
    assert_eq!(game.next().await["status"], "failed");
    assert_eq!(game.next().await["status"], "failed");
    assert_eq!(game.report(3, "/work/blog").await["ticket"], 2);
    assert_eq!(bridge.issue(), Some("Browser review is not available."));
}

#[tokio::test]
async fn invalid_report_frames_have_a_status_and_keep_other_pending_reports() {
    let app = App::new();
    let bridge = app.start();
    claimed(&bridge).await;
    let mut game = Game::connect(&app).await;
    let header = |nonce: &str| {
        json!({
            "type": "ticket.create", "nonce": nonce, "path": "/work/blog", "title": "The door is red", "body": "The door is red",
            "source": "Game", "files": ["log.txt"],
        })
    };
    let file = |nonce: &str, name: &str| json!({"type": "ticket.file", "nonce": nonce, "name": name, "data": "YQ=="});
    let first = nonce(1);
    let second = nonce(2);
    let invalid = "A0000000-0000-0000-0000-000000000001";
    game.send(&header(&first)).await;
    for (message, nonce) in [
        (header(invalid), invalid),
        (header(&second), &second),
        (file(&second, "log.txt"), &second),
    ] {
        game.send(&message).await;
        let failed = game.next().await;
        assert_eq!(failed["nonce"], nonce);
        assert_eq!(failed["status"], "failed");
    }
    game.send(&file(&first, "log.txt")).await;
    assert_eq!(game.next().await["status"], "created");

    game.send(&header(&second)).await;
    game.send(&file(&second, "wrong.txt")).await;
    game.send(&file(&second, "log.txt")).await;
    assert_eq!(game.next().await["status"], "failed");
    assert_eq!(game.next().await["status"], "failed");
}

#[tokio::test]
async fn a_game_gets_the_text_of_the_speech() {
    let app = App::new();
    let bridge = app.start();
    claimed(&bridge).await;
    let mut game = Game::connect(&app).await;
    game.send(&json!({"type": "voice.start"})).await;
    assert_eq!(game.next().await, json!({"type": "voice", "text": "The"}));
    game.send(&json!({"type": "voice.stop"})).await;
    assert_eq!(game.next().await, json!({"type": "voice", "text": "door."}));
    assert_eq!(game.next().await, json!({"type": "voice"}));

    game.send(&json!({"type": "voice.start"})).await;
    game.send(&json!({"type": "voice.stop"})).await;
    assert_eq!(game.next().await, json!({"type": "voice", "text": "The"}));
    assert_eq!(game.next().await, json!({"type": "voice", "text": "door."}));
    assert_eq!(game.next().await, json!({"type": "voice"}));

    *app.host.has_no_microphone.lock().unwrap() = true;
    game.send(&json!({"type": "voice.start"})).await;
    let failed = json!({"type": "voice", "error": "No microphone."});
    assert_eq!(game.next().await, failed);
}

/// A text mode of Windows changes these bytes, or it ends the input at the last one.
const SPECIAL_BYTES: [u8; 3] = [0x0A, 0x0D, 0x1A];

#[tokio::test]
async fn the_host_does_not_change_a_byte() {
    let app = App::new();
    let bridge = app.start();
    claimed(&bridge).await;
    let mut browser = app.browser(&[CHROMIUM_ORIGIN, PARENT_WINDOW]);

    // From the browser: the length has all of these bytes, and the text has many line ends.
    let mut text = comment(1).to_string();
    let length = usize::from_be_bytes([0, 0, 0, 0, 0, 0x0D, 0x0A, 0x1A]);
    assert_eq!(length.to_le_bytes()[..3], [0x1A, 0x0A, 0x0D]);
    while text.len() < length {
        text.push(if text.len().is_multiple_of(2) {
            '\r'
        } else {
            '\n'
        });
    }
    browser.send_text(&text).await;
    assert_eq!(browser.result().await, Ok(1));

    // From the app: the length of the answer has one of the bytes.
    for byte in SPECIAL_BYTES {
        let answer = |parent: &str| {
            json!({"type": "floors.list", "floors": [
                {"id": FLOOR, "path": PROJECT, "name": "shop"},
                {"id": 2, "path": format!("/work/{parent}/blog"), "name": "blog"},
            ]})
        };
        let parent = (1..256)
            .map(|count| "x".repeat(count))
            .find(|parent| answer(parent).to_string().len() % 256 == usize::from(byte))
            .unwrap();
        *app.host.second.lock().unwrap() = format!("/work/{parent}/blog");
        browser.send(&json!({"type": "floors.list"})).await;
        assert_eq!(browser.next().await.unwrap(), answer(&parent), "{byte:#x}");
    }
}

fn read_json(path: &Path) -> Value {
    serde_json::from_slice(&fs::read(path).unwrap()).unwrap()
}

/// All files below a folder with their contents.
fn files(folder: &Path) -> BTreeMap<PathBuf, Vec<u8>> {
    let mut found = BTreeMap::new();
    for entry in fs::read_dir(folder).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            found.extend(files(&path));
        } else {
            let data = fs::read(&path).unwrap();
            found.insert(path, data);
        }
    }
    found
}

/// The Office and the C apps can be installed and run at the same time.
#[tokio::test]
async fn the_old_extension_keeps_its_files_and_its_connection() {
    let app = App::new();
    let place = |name: &str| app.folder.path().join(name);
    let old = [
        "config/chromium/NativeMessagingHosts/com.clanker.review.json",
        "config/google-chrome/NativeMessagingHosts/com.clanker.review.json",
        "home/.mozilla/native-messaging-hosts/com.clanker.review.json",
        "data/clanker/extensions/chromium/manifest.json",
        "data/clanker/extensions/chromium/background.js",
    ];
    for name in old {
        fs::create_dir_all(place(name).parent().unwrap()).unwrap();
        fs::write(place(name), format!("old {name}")).unwrap();
    }
    let clanker = StateFolder::create(place("state/clanker")).unwrap();
    clanker.replace("bridge.json", b"old address").unwrap();
    let before = files(app.folder.path());
    let lock = clanker.try_lock("bridge.lock").unwrap();
    assert!(lock.is_some(), "the C app has its connection");

    let bridge = app.start();
    claimed(&bridge).await;
    drop(bridge);
    drop(lock);
    let after = files(app.folder.path());
    for (path, data) in &before {
        assert_eq!(after.get(path), Some(data), "{}", path.display());
    }
    let state = app.folders.app();
    assert!(after.contains_key(&state.join("bridge.json")));
    assert!(after.contains_key(&state.join("bridge.lock")));
    // The files of the Office are never in a folder of Clanker.
    let new: Vec<_> = after
        .keys()
        .filter(|path| !before.contains_key(*path))
        .collect();
    assert!(new.len() > 10);
    for path in new {
        let is_lock = *path == clanker.file("bridge.lock");
        let name = path
            .strip_prefix(app.folder.path())
            .unwrap()
            .to_string_lossy();
        assert!(
            is_lock || name.contains("clanker-office") || name.contains("office_design"),
            "{name}"
        );
    }
}

#[test]
fn each_browser_gets_its_own_extension() {
    let app = App::new();
    let folder = app.browsers().data.join("clanker-office-design");
    let _ = app.browsers().install();
    for name in [
        "background.js",
        "content.js",
        "popup.html",
        "popup.js",
        "protocol.js",
    ] {
        for browser in ["chromium", "firefox"] {
            let source = Path::new(EXTENSION).join(name);
            let copy = folder.join(browser).join(name);
            assert_eq!(fs::read(copy).unwrap(), fs::read(source).unwrap());
        }
    }
    let chromium = read_json(&folder.join("chromium/manifest.json"));
    let firefox = read_json(&folder.join("firefox/manifest.json"));
    for manifest in [&chromium, &firefox] {
        assert_eq!(manifest["name"], "Clanker Office Design");
    }
    assert_eq!(
        firefox["browser_specific_settings"]["gecko"]["id"],
        FIREFOX_ID
    );
    // Chromium makes the ID from the hash of the public key.
    let key = STANDARD.decode(chromium["key"].as_str().unwrap()).unwrap();
    let id: String = sha256_hex(&key)[..32]
        .chars()
        .map(|digit| char::from(b'a' + digit.to_digit(16).unwrap() as u8))
        .collect();
    assert_eq!(CHROMIUM_ORIGIN, format!("chrome-extension://{id}/"));
}

#[cfg(unix)]
#[test]
fn only_browsers_with_a_profile_get_the_host() {
    let app = App::new();
    let place = |name: &str| app.folder.path().join(name);
    fs::create_dir_all(place("config/chromium")).unwrap();
    assert_eq!(app.browsers().install(), Vec::<String>::new());
    let path = place("config/chromium/NativeMessagingHosts/com.clanker.office_design.json");
    let manifest = read_json(&path);
    assert_eq!(manifest["name"], HOST_NAME);
    assert_eq!(manifest["path"], HOST);
    assert_eq!(manifest["allowed_origins"], json!([CHROMIUM_ORIGIN]));
    assert!(!place("config/google-chrome").exists() && !place("home").exists());

    fs::create_dir_all(place("home/.mozilla")).unwrap();
    let mut browsers = app.browsers();
    browsers.host_program = place("gone");
    let problems = browsers.install();
    assert_eq!(problems.len(), 1);
    assert!(problems[0].starts_with("The browser review host is missing"));
    let path = place("home/.mozilla/native-messaging-hosts/com.clanker.office_design.json");
    let manifest = read_json(&path);
    assert_eq!(manifest["allowed_extensions"], json!([FIREFOX_ID]));
}

/// The keys of these tests are below a key that no browser reads.
#[cfg(windows)]
mod registry {
    use windows_registry::CURRENT_USER;

    use super::*;

    const OLD_HOST: &str = "com.clanker.review";
    const CHROMIUM_KEYS: [(&str, &str); 3] = [
        (r"Google\Chrome", "Google/Chrome/User Data"),
        ("Chromium", "Chromium/User Data"),
        (r"Microsoft\Edge", "Microsoft/Edge/User Data"),
    ];

    /// Remove the keys of a test.
    struct Keys(BrowserFolders);

    impl Drop for Keys {
        fn drop(&mut self) {
            let _ = CURRENT_USER.remove_tree(&self.0.places.software);
        }
    }

    impl Keys {
        fn manifest(&self, browser: &str) -> Option<Value> {
            let key = CURRENT_USER.open(self.0.places.key(browser)).ok()?;
            Some(read_json(Path::new(&key.get_string("").unwrap())))
        }
    }

    #[test]
    fn each_browser_gets_the_current_path_of_the_host() {
        let app = App::new();
        let mut keys = Keys(app.browsers());
        assert_eq!(keys.0.install(), Vec::<String>::new());
        // Without a profile, only Firefox gets the host.
        assert!(
            CHROMIUM_KEYS
                .iter()
                .all(|(key, _)| keys.manifest(key).is_none())
        );
        assert_eq!(
            keys.manifest("Mozilla").unwrap()["allowed_extensions"],
            json!([FIREFOX_ID])
        );

        for (_, profile) in CHROMIUM_KEYS {
            fs::create_dir_all(keys.0.places.local_data.join(profile)).unwrap();
        }
        let old = format!(
            r"{}\Google\Chrome\NativeMessagingHosts\{OLD_HOST}",
            keys.0.places.software
        );
        let old = CURRENT_USER.create(old).unwrap();
        old.set_string("", "old").unwrap();
        // The user moved the folder of the app to a path with other characters.
        let moved = app.folder.path().join("n\u{e9}w app/host.exe");
        fs::create_dir_all(moved.parent().unwrap()).unwrap();
        fs::copy(HOST, &moved).unwrap();
        for host in [PathBuf::from(HOST), moved] {
            keys.0.host_program.clone_from(&host);
            assert_eq!(keys.0.install(), Vec::<String>::new());
            for (key, _) in CHROMIUM_KEYS {
                let manifest = keys.manifest(key).unwrap();
                assert_eq!(manifest["name"], HOST_NAME);
                assert_eq!(manifest["type"], "stdio");
                assert_eq!(manifest["path"], host.to_str().unwrap());
                assert_eq!(manifest["allowed_origins"], json!([CHROMIUM_ORIGIN]));
                assert!(manifest.get("allowed_extensions").is_none());
            }
            let manifest = keys.manifest("Mozilla").unwrap();
            assert_eq!(manifest["path"], host.to_str().unwrap());
        }
        assert_eq!(old.get_string("").unwrap(), "old");
    }

    #[test]
    fn a_failure_tells_the_browser_and_the_cause() {
        let app = App::new();
        let mut keys = Keys(app.browsers());
        // Windows permits at most 255 characters in the name of a key.
        keys.0.places.software.push_str(&"x".repeat(300));
        let problems = keys.0.install();
        assert_eq!(problems.len(), 1, "{problems:?}");
        let start = "Could not register the browser review host for Firefox: ";
        assert!(problems[0].len() > start.len() && problems[0].starts_with(start));
        println!("{}", problems[0]);
    }
}

#[tokio::test]
async fn control_requests_go_directly_to_the_authenticated_host() {
    let app = App::new();
    let bridge = app.start();
    claimed(&bridge).await;
    let mut client = Game::connect(&app).await;
    client
        .send(&json!({
            "type": "command.create", "path": "/work/blog", "nonce": nonce(1),
            "form": {"name": "Build", "description": "Build project", "line": "cargo build",
                     "cwd": ".", "profile": {}, "timeout_seconds": 30, "singleton": true}
        }))
        .await;
    assert_eq!(
        client.next().await,
        json!({
            "type": "status", "status": "created", "office": "blog", "nonce": nonce(1),
            "command": 2, "name": "Build"
        })
    );
    client
        .send(&json!({"type": "settings.set", "theme": "warm-amber", "sounds": false}))
        .await;
    assert_eq!(
        client.next().await,
        json!({
            "type": "status", "status": "ok", "theme": "warm-amber", "sounds": false
        })
    );
    for (message, status) in [
        (json!({"type": "machine.list", "path": PROJECT}), "ok"),
        (json!({"type": "agent.list", "path": PROJECT}), "ok"),
        (
            json!({"type": "agent.fire", "path": PROJECT, "id": 0}),
            "failed",
        ),
        (
            json!({"type": "job.stop", "path": PROJECT, "id": 1}),
            "failed",
        ),
        (
            json!({"type": "machine.set_secret", "path": PROJECT, "id": "test", "name": "TOKEN"}),
            "failed",
        ),
        (
            json!({"type": "command.list", "path": PROJECT, "nonce": 1}),
            "failed",
        ),
        (json!({"type": "agent.list", "path": "/closed"}), "closed"),
    ] {
        client.send(&message).await;
        assert_eq!(client.next().await["status"], status, "{message}");
    }
    client
        .send(&json!({"type": "machine.calls", "path": PROJECT, "id": "test", "nonce": nonce(2)}))
        .await;
    assert_eq!(
        client.next().await,
        json!({
            "type": "status", "status": "failed", "nonce": nonce(2),
            "error": "The response exceeds the 12 MiB bridge frame limit."
        })
    );
    client
        .send(&json!({"type": "machine.list", "path": PROJECT}))
        .await;
    assert_eq!(client.next().await["status"], "ok");
    let mut browser = app.browser(&[CHROMIUM_ORIGIN, PARENT_WINDOW]);
    browser
        .send(&json!({"type": "settings.set", "sounds": false}))
        .await;
    assert_eq!(browser.next().await, None);
    let mut browser = app.browser(&[CHROMIUM_ORIGIN, PARENT_WINDOW]);
    browser
        .send(&json!({"type": "command.start", "path": PROJECT, "id": 1}))
        .await;
    assert_eq!(browser.next().await, None);
}
