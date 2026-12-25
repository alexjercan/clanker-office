//! The scenes of the Building Directory, and of the windows at the start of a project.

use office_app::input::Key;

use crate::common::floor_id;
use crate::computer::{drag, themes};
use crate::scenes::{Scene, Stage, Stand, Step, lounge, rest, scene};

pub const DOOR: (f32, f32) = (512.0, 32.0);
const EVICT: &str = "Evict...";
const ENTER: &str = "Enter Office \u{2192}";
/// The first row of the subfolders.
const FIRST_FOLDER: (f32, f32) = (600.0, 146.0);
const WORKSPACE: [&str; 8] = [
    "assets", "build", "fake-bin", "modules", "projects", "src", "tests", "vendor",
];
/// The recent offices of a long list, without the open one.
const COUNT: u32 = 30;
const RECENT_BAR: (f32, (f32, f32)) = (467.0, (96.0, 408.0));

impl Stage {
    /// Each run of the C tests had its own folder.
    fn root(&self, names: [&str; 3]) -> String {
        format!("/tmp/clanker-chat-{}", self.by_theme(names))
    }

    fn open_floor(&self, floor: u32, path: &str) {
        self.floor.change(|view| {
            view.floor = floor_id(floor);
            view.path = path.into();
        });
    }

    fn open_door(&mut self) {
        self.is_window = true;
        self.click(DOOR.0, DOOR.1);
    }
}

fn plain(stage: &mut Stage) {
    let home = "/tmp/clanker-chat-3sveyt9b/workspace";
    stage.open_floor(1, home);
    stage.office.set_folder(home, &WORKSPACE);
    stage.open_door();
}

fn evict(stage: &mut Stage) {
    plain(stage);
    stage.steps.push(Step::Press(EVICT));
}

fn browse(stage: &mut Stage) {
    let root = stage.root(["zkf39cf4", "jvs4yxb6", "la51dkop"]);
    let home = format!("{root}/workspace");
    stage.hire(1, "Ada", 1);
    stage.open_floor(1, &home);
    stage.office.set_folder(&root, &["teams", "workspace"]);
    stage
        .office
        .set_folder(&format!("{root}/teams"), &["blue", "red"]);
    stage.open_door();
    stage.steps.push(Step::Press("Up"));
    stage.click(FIRST_FOLDER.0, FIRST_FOLDER.1);
}

fn recent(stage: &mut Stage) {
    let root = stage.root(["zkf39cf4", "jvs4yxb6", "la51dkop"]);
    let home = format!("{root}/workspace");
    stage.hire(1, "Grace", 1);
    stage.open_floor(2, &format!("{root}/teams/blue"));
    stage.office.add_closed(1, &home);
    stage.office.set_folder(&home, &WORKSPACE);
    stage.open_door();
    stage.key(Key::KEY_DOWN);
}

fn missing(stage: &mut Stage) {
    let root = stage.root(["qgkfsa3t", "dlr2y9ny", "lwc4s6f9"]);
    stage.open_floor(2, &format!("{root}/workspace"));
    stage.office.add_closed(1, &format!("{root}/gone"));
    stage.open_door();
    stage.key(Key::KEY_DOWN);
    stage.steps.push(Step::Press(ENTER));
}

fn long(stage: &mut Stage) {
    let root = stage.root(["qgkfsa3t", "dlr2y9ny", "lwc4s6f9"]);
    stage.open_floor(COUNT + 2, &format!("{root}/workspace"));
    for i in 0..=COUNT {
        let path = format!("{root}/team-{i:02}");
        stage.office.set_folder(&path, &[]);
        stage.office.add_closed(COUNT + 1 - i, &path);
    }
    stage.open_door();
    for _ in 0..6 {
        stage.key(Key::KEY_DOWN);
    }
}

fn small(stage: &mut Stage) {
    long(stage);
    stage.steps.push(Step::Resize(640, 360));
}

fn scroll(stage: &mut Stage) {
    let home = format!(
        "{}/workspace",
        stage.root(["w30dh0ow", "sut5n56a", "0bxt0jke"])
    );
    stage.hire(1, "Ada", 1);
    stage.stands = Some(stage.by_theme([ADA_RESTS, ADA_RESTS, ADA]));
    stage.open_floor(COUNT + 1, &home);
    let mut names = WORKSPACE.to_vec();
    names.insert(3, "many");
    stage.office.set_folder(&home, &names);
    for i in 0..COUNT {
        stage
            .office
            .add_closed(COUNT - i, &format!("/tmp/office-{i:02}"));
    }
    stage.open_door();
    drag(stage, RECENT_BAR.0, RECENT_BAR.1);
}

fn start(stage: &mut Stage) {
    stage.is_start = true;
    stage.office.close_all();
    let places = "/tmp/clanker-chat-kkcsgj72/places";
    for (floor, name) in [(2, "alpha"), (1, "beta")] {
        let path = format!("{places}/{name}");
        stage.office.set_folder(&path, &[]);
        stage.office.add_closed(floor, &path);
    }
}

fn start_first(stage: &mut Stage) {
    stage.is_start = true;
    stage.office.close_all();
    let places = "/tmp/clanker-chat-kkcsgj72/places";
    stage.start_folder = places.into();
    stage.office.set_folder(places, &["alpha", "beta"]);
}

const EMPTY: &[Stand] = &[];
const ADA: &[Stand] = &[lounge(1)];
const ADA_RESTS: &[Stand] = &[rest(1)];
const GRACE: &[Stand] = &[lounge(1)];

pub const DIRECTORY_SCENES: &[Scene] = themes! {
    "directory", plain, EMPTY;
    "directory-browse", browse, ADA;
    "directory-evict", evict, EMPTY;
    "directory-long", long, EMPTY;
    "directory-missing", missing, EMPTY;
    "directory-recent", recent, GRACE;
    "directory-scroll", scroll, ADA;
    "directory-small", small, EMPTY;
    "directory-start", start, EMPTY;
};

pub const FIRST_START: Scene = scene("directory-start-first", 0.0, start_first, EMPTY);
