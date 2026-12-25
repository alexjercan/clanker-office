//! Browser review with the real native host. All folders are private.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use office_core::ids::{AgentId, FloorId};
use office_core::state::{Folders, StateFolder, sha256_hex};
use office_mcp::browser::bridge::{
    Bridge, BridgeOptions, Delivery, ReviewAgent, ReviewFloor, ReviewHost,
};
use office_mcp::browser::install::BrowserFolders;
use office_mcp::browser::{CHROMIUM_ORIGIN, FIREFOX_ID, HOST_NAME};
use serde_json::{Value, json};
use tempfile::TempDir;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::process::{Child, ChildStdin, ChildStdout, Command};

const LIMIT: Duration = Duration::from_secs(10);
const HOST: &str = env!("CARGO_BIN_EXE_clanker-office-design-host");
const EXTENSION: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../../extension");
const WORKSPACE: u32 = 1;
/// Windows browsers give this after the origin.
const PARENT_WINDOW: &str = "--parent-window=0";
const PROJECT: &str = "/work/shop";

struct FakeHost {
    captures: PathBuf,
    /// The name of the first agent.
    name: Mutex<String>,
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
            agents: vec![
                agent(1, &self.name.lock().unwrap(), true),
                agent(2, "Bob", false),
            ],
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
        Self {
            folders: Folders::new(folder.path().join("state"), folder.path().join("config")),
            host: Arc::new(FakeHost {
                captures: folder.path().to_owned(),
                name: Mutex::new("Ada".to_owned()),
                delivery: Mutex::new(Delivery::Waiting),
                prompts: Mutex::default(),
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

    fn set(&self, delivery: Delivery) {
        *self.host.delivery.lock().unwrap() = delivery;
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
    let mut browser = app.browser(&[CHROMIUM_ORIGIN, PARENT_WINDOW]);
    browser.send(&json!({"type": "agents"})).await;
    assert_eq!(
        browser.next().await.unwrap(),
        json!({"type": "agents", "workspaces": [{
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
    let mut browser = app.browser(&[CHROMIUM_ORIGIN, PARENT_WINDOW]);
    let refused = [
        (
            "agent",
            json!(9),
            "The pinned agent is not in the connected app. Choose an agent for this tab again.",
        ),
        (
            "workspace",
            json!(2),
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
    let mut browser = app.browser(&[CHROMIUM_ORIGIN, PARENT_WINDOW]);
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
    let data = folder.read("browser.json").unwrap().unwrap();
    let mut address: Value = serde_json::from_slice(&data).unwrap();
    assert_eq!(address["token"].as_str().unwrap().len(), 48);
    address["token"] = json!("0".repeat(48));
    folder
        .replace("browser.json", address.to_string().as_bytes())
        .unwrap();
    let mut browser = app.browser(&[CHROMIUM_ORIGIN, PARENT_WINDOW]);
    browser.send(&json!({"type": "agents"})).await;
    assert_eq!(browser.next().await, None);
}

/// A text mode of Windows changes these bytes, or it ends the input at the last one.
const SPECIAL_BYTES: [u8; 3] = [0x0A, 0x0D, 0x1A];

#[tokio::test]
async fn the_host_does_not_change_a_byte() {
    let app = App::new();
    let bridge = app.start();
    claimed(&bridge).await;
    app.set(Delivery::Sent);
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
    assert_eq!(browser.status().await, state("waiting"));
    assert_eq!(browser.status().await, state("sent"));

    // From the app: the length of the answer has one of the bytes.
    for byte in SPECIAL_BYTES {
        let answer = |name: &str| {
            json!({"type": "agents", "workspaces": [{
                "id": WORKSPACE, "path": PROJECT, "agents": [
                    {"id": 1, "name": name, "running": true},
                    {"id": 2, "name": "Bob", "running": false},
                ],
            }]})
        };
        let name = (0..256)
            .map(|count| "x".repeat(count))
            .find(|name| answer(name).to_string().len() % 256 == usize::from(byte))
            .unwrap();
        app.host.name.lock().unwrap().clone_from(&name);
        browser.send(&json!({"type": "agents"})).await;
        assert_eq!(browser.next().await.unwrap(), answer(&name), "{byte:#x}");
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
    let clanker = StateFolder::create(app.folders.clanker()).unwrap();
    clanker.replace("browser.json", b"old address").unwrap();
    let before = files(app.folder.path());
    let lock = clanker.try_lock("browser.lock").unwrap();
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
    assert!(after.contains_key(&state.join("browser.json")));
    assert!(after.contains_key(&state.join("browser.lock")));
    // The files of the Office are never in a folder of Clanker.
    let new: Vec<_> = after
        .keys()
        .filter(|path| !before.contains_key(*path))
        .collect();
    assert!(new.len() > 10);
    for path in new {
        let is_lock = *path == app.folders.clanker().join("browser.lock");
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
