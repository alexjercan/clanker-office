//! The scenes of the whiteboard.

use office_app::input::Key;
use office_core::todo::{TodoChange, TodoFields, TodoStatus};

use crate::common::{Task, todos};
use crate::computer::themes;
use crate::scenes::{Scene, Stage, Stand, Step, lounge, rest, scene};

const BOARD: (f32, f32) = (320.0, 32.0);
const ROW: &str = "To-do";
const TITLE: &str = "Title";
const DELETE: &str = "Delete...";
const CONFIRM: &str = "Yes, delete";
const ADD_SUBTASK: &str = "Add subtask";

impl Stage {
    fn tasks(&self, list: &[Task]) {
        self.floor.change(|view| view.todos = todos(list).into());
    }

    fn describe(&self, id: u32, text: &str) {
        let change = TodoChange::Update {
            id: office_core::ids::TodoId::new(id).unwrap(),
            fields: TodoFields {
                description: Some(text.into()),
                ..TodoFields::default()
            },
        };
        self.floor.change_todos(change).unwrap();
    }

    pub fn open_board(&mut self) {
        self.open_prop(BOARD);
    }

    pub fn press(&mut self, name: &'static str) {
        self.steps.push(Step::Press(name));
    }

    pub fn choose(&mut self, name: &'static str, item: &'static str) {
        self.steps.push(Step::Choose(name, item));
    }

    pub fn hover(&mut self, name: &'static str, item: &'static str) {
        self.steps.push(Step::Hover(name, item));
    }
}

fn plan(stage: &mut Stage) {
    use TodoStatus::{Blocked, Cancelled, Completed, InProgress};
    stage.hire(1, "Ada", 1);
    stage.hire(2, "Bob", 2);
    stage.hire(3, "Cleo", 3);
    stage.tasks(&[
        (1, "Release version 2", InProgress, None, Some(1)),
        (2, "Draw the interface", InProgress, Some(1), Some(2)),
        (3, "Pick the colors", Completed, Some(2), None),
        (4, "Draw the clock", InProgress, Some(2), Some(3)),
        (5, "Write the documents", Blocked, Some(1), None),
        (6, "Old plan", Cancelled, None, None),
    ]);
    stage.describe(1, "Ship the new Office.\n\nCheck both platforms first.");
    stage.open_board();
    stage.choose(ROW, "Release version 2");
}

fn subtask(stage: &mut Stage) {
    plan(stage);
    stage.press(ADD_SUBTASK);
    stage.steps.push(Step::Text("Test on Windows"));
    stage.steps.push(Step::Point(5.0, 5.0));
}

fn delete(stage: &mut Stage) {
    plan(stage);
    stage.press(DELETE);
}

fn wall(stage: &mut Stage) {
    use TodoStatus::{InProgress, Pending};
    stage.hire(1, "Ada", 1);
    stage.tasks(&[
        (1, "Paint the wall", InProgress, None, Some(1)),
        (2, "Buy paint", Pending, Some(1), None),
    ]);
    stage.open_board();
    stage.choose(ROW, "Paint the wall");
}

fn delete_hover(stage: &mut Stage) {
    wall(stage);
    stage.hover(DELETE, "");
}

fn delete_confirm_hover(stage: &mut Stage) {
    wall(stage);
    stage.press(DELETE);
    stage.hover(CONFIRM, "");
}

fn empty(stage: &mut Stage) {
    stage.open_board();
}

fn ada_bob(stage: &mut Stage) {
    stage.hire(1, "Ada", 1);
    stage.hire(2, "Bob", 2);
}

fn filter(stage: &mut Stage) {
    use TodoStatus::{Blocked, Cancelled, Completed, Pending};
    ada_bob(stage);
    stage.tasks(&[
        (4, "From an agent", Pending, None, None),
        (5, "Shipped", Completed, None, None),
        (6, "Below shipped", Blocked, Some(5), None),
        (7, "Dropped", Cancelled, None, None),
        (8, "Last one", Blocked, None, None),
    ]);
    stage.open_board();
    stage.press("Hide completed");
    stage.choose(ROW, "Last one");
    stage.key(Key::KEY_ESCAPE);
    stage.open_board();
}

fn refused(stage: &mut Stage) {
    use TodoStatus::{Completed, Pending};
    ada_bob(stage);
    stage.tasks(&[
        (1, "Paint the wall", Completed, None, Some(1)),
        (2, "Buy blue paint", Pending, Some(1), None),
    ]);
    stage.open_board();
    stage.choose(ROW, "Paint the wall");
    stage.press(ADD_SUBTASK);
    stage.steps.push(Step::Text("Too late"));
    stage.press("Add");
}

fn unsaved(stage: &mut Stage) {
    use TodoStatus::{Blocked, InProgress};
    ada_bob(stage);
    stage.tasks(&[
        (1, "Paint the wall", Blocked, None, Some(1)),
        (2, "Buy paint", InProgress, Some(1), None),
    ]);
    stage.describe(2, "Two cans");
    stage.open_board();
    stage.choose(ROW, "Buy paint");
    stage.press(TITLE);
    for _ in "paint".chars() {
        stage.key(Key::KEY_BACKSPACE);
    }
    stage.steps.push(Step::Text("blue paint"));
    stage.choose(ROW, "Paint the wall");
}

fn scroll(stage: &mut Stage) {
    stage.hire(1, "Ada", 1);
    let titles: Vec<String> = (0..30).map(|i| format!("Task {i:02}")).collect();
    let tasks: Vec<Task> = (1..)
        .zip(&titles)
        .map(|(id, title)| (id, title.as_str(), TodoStatus::Pending, None, None))
        .collect();
    stage.tasks(&tasks);
    stage.open_board();
    stage.hover(ROW, "Task 03");
    stage.steps.push(Step::Wheel(-5.0));
}

const ADA: &[Stand] = &[lounge(1)];
const ADA_BOB: &[Stand] = &[lounge(1), lounge(2)];
const TEAM: &[Stand] = &[lounge(1), lounge(2), rest(3)];

pub const WHITEBOARD_SCENES: &[Scene] = themes! {
    "whiteboard", plan, TEAM;
    "whiteboard-delete", delete, TEAM;
    "whiteboard-delete-confirm-hover", delete_confirm_hover, ADA;
    "whiteboard-delete-hover", delete_hover, ADA;
    "whiteboard-empty", empty, &[];
    "whiteboard-filter", filter, ADA_BOB;
    "whiteboard-refused", refused, ADA_BOB;
    "whiteboard-scroll", scroll, ADA;
    "whiteboard-subtask", subtask, TEAM;
    "whiteboard-unsaved", unsaved, ADA_BOB;
};
