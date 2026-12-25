//! Hire an agent, and talk to it.

use crate::screen::*;
use crate::world::*;
use std::fs;
use std::thread::sleep;
use std::time::Duration;

#[test]
fn a_message_in_the_bubble_gets_a_reply() {
    let mut world = World::new();
    fs::create_dir(world.path("home")).unwrap();
    let boss = prepare(&world, &world.project(), true).unwrap();
    world.shutdown();

    let mut screen = Screen::new();
    let mut app = start(&world, &screen);
    screen.find_window(TITLE);
    screen.wait_room();

    screen.click(BOSS);
    screen.wait_bubble(true);
    // The first click outside closes the bubble. The next one on the agent opens it with the draft.
    screen.write("Hello ");
    // This key makes a picture in the current folder in a normal Raylib program.
    screen.key("F12");
    screen.click(FLOOR);
    screen.wait_bubble(false);
    screen.click(BOSS);
    screen.wait_bubble(true);
    screen.write("office");
    screen.save("draft");
    screen.key("Return");
    let transcript = world
        .state(&world.project())
        .join("transcripts/agent-1.jsonl");
    until("the reply is saved", || {
        let text = fs::read_to_string(&transcript).ok()?;
        text.contains("Echo: Hello office").then_some(())
    });
    sleep(Duration::from_millis(500));
    screen.save("reply");
    screen.key("Escape");
    screen.wait_bubble(false);

    // The agent goes back to the lounge. Then nothing moves.
    let process = app.0.id();
    until("the program is quiet", || {
        let before = processor_time(process);
        sleep(QUIET);
        let part = (processor_time(process) - before) / QUIET.as_secs_f64();
        (part < QUIET_PART).then_some(())
    });
    end(&world, &mut app);
    let files = fs::read_dir(world.project()).unwrap().count();
    assert_eq!(files, 0, "the app wrote into the project");

    world.start();
    let floor = world.open();
    assert_eq!(floor.prompts(boss), ["Hello office"]);
    assert_eq!(floor.replies(boss), ["Echo: Hello office"]);
}

#[test]
fn a_new_agent_answers_in_its_computer() {
    let mut world = World::new();
    fs::create_dir(world.path("home")).unwrap();
    let project = world.project();
    prepare(&world, &project, false);
    world.shutdown();
    let mut screen = Screen::new();
    let _app = start(&world, &screen);
    screen.find_window(TITLE);
    screen.wait_room();

    screen.click(DESK_3);
    screen.wait_window();
    screen.click(FORM_NAME);
    screen.write("Ada");
    screen.save("hire");
    screen.click(FORM_HIRE);
    screen.wait_room();
    screen.key("3");
    screen.wait_window();
    screen.click(COMPOSER);
    screen.write("Hello Ada");
    screen.key("Return");
    wait_transcript(&world, &project, "Echo: Hello Ada");
    screen.wait_reply();
    screen.save("hire-reply");
}
