//! The work of an agent in a separate copy of the project, with a real Git, the mouse and the keyboard.
use std::fs;
use std::path::Path;
use std::thread::sleep;

use office_core::harness::Harness;
use office_core::todo::TODOS_FILE;
use serde_json::{Value, json};

use crate::screen::*;
use crate::tickets::changes;
use crate::world::*;

const WORK_TAB: (u32, u32) = (461, 217);
const SEND_BACK: (u32, u32) = (443, 481);
/// Also the button that sends the text.
const APPROVE: (u32, u32) = (518, 481);
/// The first new line of the file.
const NEW_LINE: (u32, u32) = (400, 384);
const ADD_COMMENT: (u32, u32) = (480, 439);
/// Edit in a saved comment. The editor has nothing here.
const EDIT_COMMENT: (u32, u32) = (460, 404);
/// Only the form for the text to the agent has it here.
const CANCEL: (u32, u32) = (227, 481);
/// The to-do in the list of the whiteboard, and the button of its form.
const TODO: (u32, u32) = (492, 248);
const SHOW_WORK: (u32, u32) = (783, 454);
/// The right side of the page, and the row of the buttons.
const PANE: ((usize, usize), (usize, usize)) = ((210, 290), (330, 170));
const BUTTONS: ((usize, usize), (usize, usize)) = ((210, 468), (340, 28));
/// The whiteboard and the page of the work are at another place than the computer.
const BOARD_PANE: ((usize, usize), (usize, usize)) = ((620, 250), (320, 180));
const APPROVE_FROM_BOARD: (u32, u32) = (848, 481);
const APP: &str = "app.txt";

fn todo(world: &World) -> Value {
    let path = world.state(&world.project()).join(TODOS_FILE);
    let file: Value = serde_json::from_slice(&fs::read(path).unwrap()).unwrap();
    file["tasks"][0].clone()
}

fn wait_work(world: &World, what: &str, is_it: impl Fn(&Value) -> bool) -> Value {
    until(what, || {
        let work = todo(world)["work"].clone();
        is_it(&work).then_some(work)
    })
}

#[test]
fn work_goes_from_a_comment_to_the_approval() {
    let mut world = World::new();
    let home = world.path("home");
    fs::create_dir(&home).unwrap();
    world.repository(&home);
    prepare_team(
        &world,
        &world.project(),
        &[form("Boss", Harness::Claude, None)],
    );
    world.shutdown();
    let mut screen = Screen::new();
    let mut app = start(&world, &screen);
    screen.find_window(TITLE);
    screen.wait_room();

    let mcp = wake_boss(&world, &screen, Harness::Claude);
    let new = json!({"title": "Draw the clock", "status": "in_progress", "assigned_to": 1});
    mcp.ok("todo_create", new);
    let started = mcp.ok("work_start", json!({"todo_id": 1}));
    let copy = Path::new(started["path"].as_str().unwrap());
    screen.key("1");
    screen.wait_window();
    changes(&screen, PANE, || screen.click(WORK_TAB));

    // The page follows the files of the agent.
    changes(&screen, PANE, || {
        fs::write(copy.join(APP), "one\n2\nthree\n").unwrap();
    });
    screen.save("work-in-progress");
    world.commit(copy, "Use a number");
    changes(&screen, BUTTONS, || {
        let submit = json!({"todo_id": 1, "summary": "It is a number."});
        mcp.ok("work_submit", submit);
    });

    // The comment is on the disk before it goes to the agent.
    changes(&screen, PANE, || screen.click(NEW_LINE));
    screen.write("Is it 2?");
    sleep(MOMENT);
    screen.save("work-comment");
    changes(&screen, PANE, || screen.click(ADD_COMMENT));
    let saved = wait_work(&world, "the comment is saved", |work| {
        work["comments"][0]["text"] == "Is it 2?"
    });
    let place = &saved["comments"][0]["place"];
    assert_eq!((&place["file"], &place["line"]), (&json!(APP), &json!(2)));
    assert_eq!(place["line_text"], "2");
    // The page knows about the save later than the disk. Until then, its buttons are off.
    screen.wait_button("the editor of the comment closes", EDIT_COMMENT);
    screen.wait_button("Send back is on", SEND_BACK);
    screen.click(SEND_BACK);
    // Without the form, the next click at this place approves the work.
    screen.wait_button("the form for the text is open", CANCEL);
    screen.write("Write the word.");
    sleep(MOMENT);
    screen.save("work-send-back");
    screen.click(APPROVE);
    wait_work(&world, "the work goes back", |work| {
        work["state"] == "in_progress" && work["comments"][0]["sent"] == true
    });
    wait_transcript(&world, &world.project(), "Is it 2?");
    let answer = json!({"todo_id": 1, "comment_id": 1, "text": "Yes. It is a word now."});
    mcp.ok("work_reply", answer);
    fs::write(copy.join(APP), "one\nTWO\nthree\n").unwrap();
    world.commit(copy, "Use a word");
    mcp.ok(
        "work_submit",
        json!({"todo_id": 1, "summary": "It is a word."}),
    );
    sleep(MOMENT);
    screen.save("work-again");

    // Escape leaves the page, and the whiteboard opens it again.
    screen.key("Escape");
    screen.wait_room();
    screen.click(WHITEBOARD);
    screen.wait_window();
    changes(&screen, BOARD_PANE, || screen.click(TODO));
    changes(&screen, BOARD_PANE, || screen.click(SHOW_WORK));
    screen.save("work-from-whiteboard");
    changes(&screen, BOARD_PANE, || screen.click(APPROVE_FROM_BOARD));
    wait_work(&world, "the work is approved", |work| {
        work["state"] == "approved"
    });
    sleep(MOMENT);
    screen.save("work-approved");
    assert_eq!(todo(&world)["status"], "completed");
    let project = world.project();
    assert_eq!(
        fs::read_to_string(project.join(APP)).unwrap(),
        "one\nTWO\nthree\n"
    );
    assert_eq!(
        world.git(&project, &["log", "--format=%s"]),
        "Draw the clock\nFirst"
    );
    assert!(world.git(&project, &["status", "--porcelain"]).is_empty());
    until("the copy goes away", || (!copy.exists()).then_some(()));
    // Escape goes back to the whiteboard, and then to the room.
    changes(&screen, BOARD_PANE, || screen.key("Escape"));
    screen.key("Escape");
    screen.wait_room();
    end(&world, &mut app);
}
