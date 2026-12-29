//! The windows of the Git station and of the TV, with a real Git and the real numbers of the computer.

use std::fs;
use std::thread::sleep;

use crate::screen::*;
use crate::world::*;

const GIT_STATION: (u32, u32) = (704, 64);
const TV: (u32, u32) = (688, 272);
const SYNC: (u32, u32) = (683, 135);
const PUSH: (u32, u32) = (725, 135);
/// Push in the question. A short address keeps it at its place.
const CONFIRM: (u32, u32) = (563, 329);
const REMOTE: &str = "../r.git";

#[test]
fn the_user_syncs_and_pushes_the_project() {
    let mut world = World::new();
    let home = world.path("home");
    fs::create_dir(&home).unwrap();
    world.repository(&home);
    let (project, remote) = (world.project(), world.path("r.git"));
    world.git(&project, &["init", "-q", "--bare", REMOTE]);
    world.git(&project, &["remote", "add", "origin", REMOTE]);
    world.git(&project, &["push", "-q", "-u", "origin", "main"]);
    // Another person sends a commit.
    let other = world.path("other");
    world.git(&project, &["clone", "-q", REMOTE, "../other"]);
    fs::write(other.join("other.txt"), "one\n").unwrap();
    world.commit(&other, "Of another person");
    world.git(&other, &["push", "-q"]);
    let theirs = world.git(&other, &["rev-parse", "HEAD"]);

    prepare_team(&world, &project, &[]);
    world.shutdown();
    let mut screen = Screen::new();
    let mut app = start(&world, &screen);
    screen.find_window(TITLE);
    screen.wait_room();
    screen.click(GIT_STATION);
    screen.wait_window();
    screen.wait_button("Sync is on", SYNC);
    screen.click(SYNC);
    until("the commit of the other person comes", || {
        (world.git(&project, &["rev-parse", "HEAD"]) == theirs).then_some(())
    });

    fs::write(project.join("app.txt"), "one\ntwo\n").unwrap();
    world.commit(&project, "Remove a line");
    let own = world.git(&project, &["rev-parse", "HEAD"]);
    // Without a new commit, the button is off.
    screen.wait_button("Push is on", PUSH);
    screen.save("git");
    screen.click(PUSH);
    screen.wait_button("the question is open", CONFIRM);
    screen.save("git-push");
    assert_eq!(world.git(&remote, &["rev-parse", "main"]), theirs);
    screen.click(CONFIRM);
    until("the commit goes to the remote", || {
        (world.git(&remote, &["rev-parse", "main"]) == own).then_some(())
    });
    sleep(MOMENT);
    screen.save("git-pushed");

    screen.key("Escape");
    screen.wait_room();
    screen.click(TV);
    screen.wait_window();
    sleep(MOMENT * 5);
    screen.save("tv");
    end(&world, &mut app);
}
