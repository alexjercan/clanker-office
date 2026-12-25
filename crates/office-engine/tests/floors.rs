//! Several live floors in one app.

mod common;

use std::ffi::OsString;
use std::fs;
use std::path::PathBuf;
use std::time::Duration;

use common::{Mcp, World, until};
use office_core::agent::AgentState;
use office_core::api::{
    CloseResult, Command, FloorWork, FolderContents, OfficeApi, OpenAnswer, OpenState,
};
use office_core::harness::Harness;
use office_core::transcript::RecordBody;
use office_engine::FLOOR_LIMIT;
use office_mcp::browser::install::BrowserFolders;
use office_mcp::browser::{CHROMIUM_ORIGIN, native};
use serde_json::{Value, json};
use tokio::io::{AsyncReadExt, AsyncWriteExt, DuplexStream};

#[test]
fn two_floors_with_equal_agent_ids_do_not_mix() {
    let world = World::new();
    let first = world.open();
    let second = world.open_at(&world.add_project("other"));
    assert_ne!(first.api.id(), second.api.id());
    let ada = first.hire("Ada", Harness::Codex, None);
    let mcp_first = world.mcp(Harness::Codex);
    let bob = second.hire("Bob", Harness::Codex, None);
    let mcp_second = until("the second process", || {
        Some(world.mcp(Harness::Codex)).filter(|mcp| mcp.token != mcp_first.token)
    });
    assert_eq!(ada, bob, "both floors start with the same ID");
    first.turn(ada, "of the first");
    second.hold(bob);
    assert_eq!(first.agent(ada).summary.state(), AgentState::Idle);
    assert_eq!(first.prompts(ada), ["of the first"]);
    assert_eq!(second.prompts(bob), ["wait"]);

    let names = |mcp: &Mcp| mcp.ok("list_agents", json!({})).to_string();
    assert!(names(&mcp_first).contains("Ada") && !names(&mcp_first).contains("Bob"));
    assert!(names(&mcp_second).contains("Bob") && !names(&mcp_second).contains("Ada"));
    mcp_first.ok("todo_create", json!({"title": "Only here"}));
    assert_eq!(first.view().todos.save().tasks.len(), 1);
    assert_eq!(second.view().todos.save().tasks.len(), 0);
    // The credential of one floor does not open the other floor.
    let wrong = Mcp {
        url: mcp_second.url.clone(),
        token: mcp_first.token.clone(),
    };
    let (status, _) = wrong.post(&json!({"jsonrpc": "2.0", "id": 1, "method": "ping"}));
    assert_eq!(status, "HTTP/1.1 401 Unauthorized");

    first.api.save_draft(ada, "draft");
    assert_eq!(second.api.draft(bob), "");
    let floors = world.office().floors();
    assert_eq!(floors.len(), 2);
    assert_eq!(floors[0].floor, second.api.id(), "the newest is first");
    assert_eq!(floors[0].live.unwrap().working_agents, 1);
    assert_eq!(floors[1].live.unwrap(), FloorWork::default());
}

#[test]
fn a_ninth_floor_unloads_the_oldest_floor_that_sleeps() {
    let world = World::new();
    let projects: Vec<PathBuf> = (0..=FLOOR_LIMIT)
        .map(|number| world.add_project(&format!("p{number}")))
        .collect();
    let mut floors = Vec::new();
    for project in &projects[..FLOOR_LIMIT] {
        floors.push(world.open_at(project));
    }
    // The oldest floor has work, and the second one has an agent that is awake.
    let ada = floors[0].hire("Ada", Harness::Codex, None);
    floors[0].hold(ada);
    floors[1].hire("Bob", Harness::Claude, None);
    let ids: Vec<_> = floors.iter().map(|floor| floor.api.id()).collect();
    let ninth = world.open_at(&projects[FLOOR_LIMIT]);
    let live = |index: usize| world.office().floor(ids[index]).is_some();
    assert!(live(0) && live(1) && !live(2) && live(3));
    assert_eq!(floors[0].agent(ada).summary.state(), AgentState::Active);
    let entry = world.office().floors();
    let entry = entry.iter().find(|entry| entry.floor == ids[2]).unwrap();
    assert_eq!(entry.live, None);
    // Its number stays, and its lock is free.
    let again = world.open_at(&projects[2]);
    assert_eq!(again.api.id(), ids[2]);
    assert!(!live(3), "now the next one had to go");
    drop(ninth);
}

#[test]
fn an_eviction_never_stops_a_working_agent() {
    let world = World::new();
    let mut floors = Vec::new();
    for number in 0..FLOOR_LIMIT {
        let floor = world.open_at(&world.add_project(&format!("p{number}")));
        let harness = Harness::ALL[number % Harness::ALL.len()];
        let id = floor.hire("Ada", harness, None);
        floors.push((floor, id));
    }
    let (working, ada) = &floors[0];
    working.hold(*ada);
    let opening = world.office().open(&world.project());
    assert_eq!(world.opened(opening), OpenState::TooManyFloors);
    // Nothing stopped.
    for (floor, id) in &floors {
        assert_ne!(floor.agent(*id).summary.state(), AgentState::Sleeping);
    }
    assert_eq!(
        world.answer(opening, OpenAnswer::Retry),
        OpenState::TooManyFloors
    );
    let CloseResult::Working(work) = world.office().close(working.api.id(), false) else {
        panic!("the floor has work");
    };
    assert_eq!((work.working_agents, work.is_working()), (1, true));
    assert!(world.office().floor(working.api.id()).is_some());
    // The user closes it, and then there is room.
    assert_eq!(
        world.office().close(working.api.id(), true),
        CloseResult::Closing
    );
    assert_eq!(
        world.office().close(working.api.id(), true),
        CloseResult::NotOpen
    );
    assert!(matches!(
        world.answer(opening, OpenAnswer::Retry),
        OpenState::Ready(_)
    ));
}

#[test]
fn a_second_app_cannot_open_a_live_floor() {
    let mut world = World::new();
    let floor = world.open();
    let ada = floor.hire("Ada", Harness::Claude, None);
    floor.turn(ada, "first");
    let number = floor.api.id();
    drop(floor);
    let other = office_engine::Office::start(office_engine::OfficeOptions {
        folders: world.folders(),
        resources: common::resources(),
        environment: world.environment.clone(),
        runtime: world.runtime.handle().clone(),
        idle_sleep: world.idle_sleep,
        browsers: None,
    });
    let opening = other.open(&world.project());
    let state = until("the answer", || {
        Some(other.opening(opening)).filter(|state| *state != OpenState::Opening)
    });
    let OpenState::Failed(error) = state else {
        panic!("{state:?}");
    };
    assert!(!error.is_empty());
    world.shutdown();
    // The lock is free after the end of the first app.
    let opening = other.open(&world.project());
    let state = until("the project opens", || {
        Some(other.opening(opening)).filter(|state| *state != OpenState::Opening)
    });
    assert_eq!(state, OpenState::Ready(number));
    let missing = other.open(&world.path("no-such-folder"));
    let state = until("the answer", || {
        Some(other.opening(missing)).filter(|state| *state != OpenState::Opening)
    });
    assert!(matches!(state, OpenState::Failed(error) if error.contains("no-such-folder")));
    other.shutdown();
}

async fn send(browser: &mut DuplexStream, message: &Value) {
    let text = message.to_string();
    let length = u32::try_from(text.len()).unwrap();
    browser.write_all(&length.to_le_bytes()).await.unwrap();
    browser.write_all(text.as_bytes()).await.unwrap();
}

async fn next(browser: &mut DuplexStream) -> Value {
    let read = async {
        let length = browser.read_u32_le().await.unwrap();
        let mut data = vec![0; length as usize];
        browser.read_exact(&mut data).await.unwrap();
        serde_json::from_slice(&data).unwrap()
    };
    tokio::time::timeout(common::LIMIT, read).await.unwrap()
}

#[test]
fn a_browser_comment_wakes_the_pinned_agent_of_its_floor() {
    let mut world = World::with_sleep(Duration::from_millis(300));
    fs::create_dir_all(world.path("config/chromium")).unwrap();
    world.browsers = Some(BrowserFolders {
        home: world.path("home"),
        config: world.path("config"),
        data: world.path("data"),
        host_program: world.path("clanker-browser-host"),
        extension: concat!(env!("CARGO_MANIFEST_DIR"), "/../../extension").into(),
    });
    world.restart();
    let first = world.open();
    let second = world.open_at(&world.add_project("other"));
    let eve = first.hire("Eve", Harness::Claude, None);
    let bob = second.hire("Bob", Harness::Codex, None);
    second.wait_asleep(bob);
    until("this app has browser review", || {
        second.view().browser_issue.is_none().then_some(())
    });

    let (mut browser, host) = tokio::io::duplex(64 << 10);
    let (input, output) = tokio::io::split(host);
    let folders = world.folders();
    let relay = world.runtime.spawn(async move {
        native::run(
            &[OsString::from(CHROMIUM_ORIGIN)],
            Some(folders),
            input,
            output,
        )
        .await
    });
    world.runtime.block_on(async {
        send(&mut browser, &json!({"type": "agents"})).await;
        let list = next(&mut browser).await;
        let workspaces = list["workspaces"].as_array().unwrap().clone();
        let path = second.view().path.display().to_string();
        let mine = workspaces
            .iter()
            .find(|floor| floor["path"] == path)
            .unwrap();
        let message = json!({
            "type": "send", "nonce": "00000000-0000-0000-0000-000000000001",
            "workspace": mine["id"], "path": path, "agent": 1, "prompt": "Make it red",
            "url": "https://example.com/", "title": "Shop",
            "target": {"kind": "element", "selector": "button", "label": "Buy"},
            "image": "data:image/png;base64,iVBORw0KGgoA",
        });
        send(&mut browser, &message).await;
        loop {
            let status = next(&mut browser).await;
            assert_ne!(status["status"], "failed", "{status}");
            if status["status"] == "sent" {
                break;
            }
        }
    });
    second.wait_reply(bob, "Make it red");
    assert!(first.records(eve).is_empty());
    let captures = second.state_folder().join("captures");
    assert_eq!(fs::read_dir(captures).unwrap().count(), 1);
    drop(browser);
    world.runtime.block_on(relay).unwrap();
}

#[test]
fn the_directory_lists_the_subfolders() {
    let world = World::new();
    let list = |path: PathBuf| {
        let contents = world.office().list_folder(&path);
        contents.recv_timeout(common::LIMIT).unwrap()
    };
    let folder = world.add_project("tree");
    for name in ["src", "docs", ".git"] {
        fs::create_dir(folder.join(name)).unwrap();
    }
    fs::write(folder.join("notes.txt"), "").unwrap();
    std::os::unix::fs::symlink(folder.join("src"), folder.join("link")).unwrap();
    let names = ["docs", "link", "src"].map(OsString::from).to_vec();
    assert_eq!(list(folder.clone()), FolderContents::Folders(names));
    assert_eq!(list(folder.join("gone")), FolderContents::Missing);
    assert_eq!(list(folder.join("notes.txt")), FolderContents::Missing);
    // A link to itself cannot be read, for each user.
    let ring = folder.join("ring");
    std::os::unix::fs::symlink(&ring, &ring).unwrap();
    let contents = list(ring.clone());
    let FolderContents::Failed(error) = contents else {
        panic!("{contents:?}");
    };
    assert!(error.starts_with(&ring.display().to_string()), "{error}");
}

#[test]
fn the_start_has_the_theme_of_the_newest_project() {
    let mut world = World::new();
    assert_eq!(
        world.office().start_settings(),
        office_core::settings::FloorSettings::default()
    );
    let floor = world.open();
    let mut settings = floor.api.settings();
    settings.sounds = !settings.sounds;
    floor.api.save_settings(settings.clone());
    let file = floor.state_folder().join("sounds");
    drop(floor);
    world.restart();
    assert_eq!(world.office().start_settings(), settings);
    assert!(world.office().drain_notices().is_empty());

    // Damaged settings give a notice, and the start screen still works.
    world.shutdown();
    assert!(file.exists());
    fs::write(&file, "maybe").unwrap();
    world.start();
    world.office().start_settings();
    assert_eq!(world.office().drain_notices().len(), 1);
}

#[test]
fn the_user_can_forget_a_closed_floor_and_its_state_stays() {
    let world = World::new();
    let floor = world.open();
    let ada = floor.hire("Ada", Harness::Claude, None);
    floor.turn(ada, "first");
    let id = floor.api.id();
    world.office().forget(id);
    assert_eq!(world.office().floors().len(), 1, "a live floor stays");
    world.office().close(id, true);
    until("the floor is not in the list", || {
        world.office().forget(id);
        world.office().floors().is_empty().then_some(())
    });
    let floor = world.open();
    assert_eq!(floor.prompts(ada), ["first"]);
    let error = floor.error(Command::Reset {
        agent: office_core::ids::AgentId::new(9).unwrap(),
    });
    assert!(!error.is_empty());
    floor.run(Command::Reset { agent: ada });
    floor.wait_state(ada, AgentState::Idle);
    let rows = floor.texts(ada, |body: &RecordBody| Some(format!("{body:?}")));
    assert!(rows.is_empty(), "{rows:?}");
    assert_eq!(floor.turn(ada, "recall"), "First: recall");
}
