//! The scenes of the computer. All conversations are those of the tests that made the reference pictures.

use office_app::input::Key;
use office_core::agent::{Avatar, AwayReason, TurnState};
use office_core::harness::{AgentConfig, ContextUsage, Harness, Thinking};
use office_core::ids::QuestionId;
use office_core::machine::Facing;
use office_core::models::{Model, ModelCatalog};
use office_core::question::{Question, QuestionItem};
use serde_json::{Value, json};

use crate::common::{assistant, user};
use crate::scenes::{
    MEMO, Pose, Scene, Stage, Stand, Step, at, lounge, rack, rest, scene, seat, walk,
};

const DESK_KEYS: [Key; 8] = [
    Key::KEY_ONE,
    Key::KEY_TWO,
    Key::KEY_THREE,
    Key::KEY_FOUR,
    Key::KEY_FIVE,
    Key::KEY_SIX,
    Key::KEY_SEVEN,
    Key::KEY_EIGHT,
];
/// Beside the computer.
const NOWHERE: (f32, f32) = (20.0, 490.0);
const SETTINGS: Step = Step::Press("Settings");
const WHEEL_UP: f32 = 1.0;
const PI_CAPACITY: u64 = 300_000;
const PI_TURN: u64 = 123;
const ENGINEER: &str = include_str!("../../../../assets/office/prompts/engineer.md");
const SKILLS: [&str; 4] = ["attachments", "background-jobs", "questions", "todos"];
const GROUP: &str = "Group";
/// Rows of the wheel to the start of a form.
const FORM_START: f32 = 99.0;
/// A place in the conversation of the computer.
const CHAT: (f32, f32) = (468.0, 278.0);

impl Stage {
    /// Each theme had its own run of the tests: warm-amber, phosphor-green and retro-90s.
    pub fn by_theme<T: Copy>(&self, values: [T; 3]) -> T {
        let is_theme = |theme: &&str| self.name.contains(*theme);
        let index = ["phosphor-green", "retro-90s"].iter().position(is_theme);
        values[index.map_or(0, |index| index + 1)]
    }

    /// The key of the desk opens its computer.
    pub fn open_desk(&mut self, desk: usize) {
        self.is_window = true;
        self.steps.push(Step::Key(DESK_KEYS[desk - 1]));
    }

    pub fn click(&mut self, x: f32, y: f32) {
        self.steps.push(Step::Click(x, y));
    }

    pub fn move_to(&mut self, x: f32, y: f32) {
        self.steps.push(Step::Point(x, y));
    }

    pub fn key(&mut self, key: Key) {
        self.steps.push(Step::Key(key));
    }

    fn usage(&self, id: u32, used: Option<u64>, capacity: u64) {
        self.floor.change_agent(id, |agent| {
            agent.summary.context = ContextUsage { used, capacity };
        });
    }

    fn turns(&self, id: u32, count: u64) {
        self.usage(id, Some(PI_TURN * count), PI_CAPACITY);
    }

    fn threshold(&self, id: u32, threshold: u32) {
        self.floor
            .change_agent(id, |agent| agent.summary.compact_threshold = threshold);
    }

    /// Set the conversation. All records have the time of the scene.
    pub fn talk(&self, id: u32, mut records: Vec<Value>) {
        let at = (self.hour * 60 + self.minute) * 60;
        records
            .iter_mut()
            .for_each(|record| record["at"] = json!(at));
        self.floor.set_transcript(id, &records);
    }

    fn sleep_job(&self, id: u32) {
        let running = office_core::job::JobState::Running;
        self.job(id, running, 1000, &["sleep", "60"]);
    }

    /// The models and the content of the tests.
    fn choices(&self) {
        let mut models = ModelCatalog::default();
        let test = [
            (Harness::Pi, "test/gpt"),
            (Harness::Claude, "test-opus"),
            (Harness::Agy, "gemini-4-neon"),
            (Harness::Codex, "gpt-6.2-sol"),
            (Harness::Copilot, "auto"),
        ];
        for (harness, id) in test {
            let model = Model {
                id: id.into(),
                label: format!("Test {}", harness.id()),
            };
            models.add(harness, model).unwrap();
        }
        self.settings.set_models(models);
        self.content();
    }

    fn content(&self) {
        self.settings.set_skills(&SKILLS);
        self.prompts();
    }

    fn prompts(&self) {
        let prompts = [
            ("Team Lead", "Lead."),
            ("Engineer", ENGINEER.trim()),
            ("Reviewer", "Review."),
        ];
        self.settings.set_prompts(&prompts);
    }

    fn configure(&self, id: u32, harness: Harness, model: &str, thinking: Thinking) {
        self.floor.change_agent(id, |agent| {
            agent.summary.config = AgentConfig::new(harness, model, thinking).unwrap();
        });
    }

    pub fn question(&self, id: u32, items: &[(&str, &[&str], bool)]) {
        let item = |(text, options, allow_freeform): &(&str, &[&str], bool)| QuestionItem {
            text: (*text).into(),
            options: options.iter().map(|&option| option.into()).collect(),
            allow_multiple: false,
            allow_freeform: *allow_freeform,
        };
        self.floor.change_agent(id, |agent| {
            agent.summary.waiting = true;
            agent.question = Some(Question {
                id: QuestionId::new(1).unwrap(),
                items: items.iter().map(item).collect(),
            });
        });
    }
}

fn tool(name: &str, state: &str, input: Value, output: Value) -> Value {
    json!({
        "type": "tool", "name": name, "state": state,
        "report": {"harness": "pi", "input": input, "output": output, "duration_ms": 1200},
    })
}

/// A call without a time from the harness. Clanker measured it.
fn measured(mut call: Value, milliseconds: u64) -> Value {
    let report = call["report"].as_object_mut().unwrap();
    report.remove("duration_ms");
    report.insert("elapsed_ms".into(), json!(milliseconds));
    call
}

fn text(value: &str) -> Value {
    json!({"content": [{"type": "text", "text": value}]})
}

fn structured(value: Value) -> Value {
    json!({"content": [{"type": "text", "text": value.to_string()}], "structuredContent": value})
}

fn clanker(name: &str, input: Value, output: Value) -> Value {
    let name = format!("mcp__clanker__{name}");
    tool(&name, "done", input, structured(output))
}

/// The last call of each turn.
fn notes() -> Value {
    let mut output = text("Pi tool output");
    output["structuredContent"] = json!({"exit_code": 0, "wall_time_seconds": 1.2});
    let command = "head notes.txt\nprintf 'done\\n'";
    tool("bash", "done", json!({"command": command}), output)
}

fn files(kind: &str, paths: &[String]) -> Value {
    json!({"type": kind, "paths": paths})
}

/// A prompt and its turn.
fn turn(prompt: &str, number: usize) -> [Value; 3] {
    let answer = format!("pi turn {number}: {prompt}");
    [user(prompt), notes(), assistant(&answer)]
}

fn side_question() -> Value {
    json!({
        "type": "btw", "question": "Is it done?", "answer": "pi fork after 1", "state": "done",
    })
}

/// Ada printed two files.
fn first_talk(stage: &Stage) -> Vec<Value> {
    let folder = stage.by_theme(["492_5ljn", "da_l8cxa", "pjpamwpw"]);
    let paths = ["report.md", "picture.png"]
        .map(|name| format!("/tmp/clanker-chat-{folder}/workspace/{name}"));
    let mut records = vec![files("attach", &paths)];
    records.extend(turn("Hello", 1));
    records.push(side_question());
    records
}

fn ada(stage: &mut Stage) {
    stage.choices();
    stage.hire(1, "Ada", 1);
    stage.turns(1, 1);
}

/// Ada has a job.
fn hello(stage: &mut Stage) {
    stage.minute = 10;
    ada(stage);
    stage.sleep_job(1);
    stage.talk(1, first_talk(stage));
}

fn btw(stage: &mut Stage) {
    hello(stage);
    stage.open_desk(1);
}

fn btw_open(stage: &mut Stage) {
    stage.minute = stage.by_theme([11, 11, 12]);
    ada(stage);
    let mut records: Vec<Value> = turn("Hello", 1).into();
    records.push(side_question());
    stage.talk(1, records);
    stage.open_desk(1);
    stage.steps.push(Step::Press("/btw"));
    stage.move_to(NOWHERE.0, NOWHERE.1);
    stage.key(Key::KEY_PAGE_DOWN);
}

fn draft(stage: &mut Stage) {
    hello(stage);
    stage
        .floor
        .set_draft(1, "First line of a draft\nsecond line");
    stage.open_desk(1);
}

fn hire(stage: &mut Stage) {
    hello(stage);
    stage.open_desk(4);
    stage.move_to(560.0, 180.0);
}

/// Five of the looks are taken.
fn hire_looks(stage: &mut Stage) {
    stage.choices();
    for (id, (name, look)) in (1..).zip([
        ("Ada", 1),
        ("Bob", 4),
        ("Cleo", 7),
        ("Dan", 10),
        ("Eve", 16),
    ]) {
        stage.hire(id, name, id as u8);
        stage.floor.change_agent(id, |agent| {
            agent.summary.avatar = Avatar::new(look).unwrap();
        });
    }
    stage.open_desk(7);
    stage.steps.push(Step::Text("Finn"));
    stage.scroll("Reports to", "Avatar", "15");
    stage.choose("Avatar", "12");
}

fn hire_looks_small(stage: &mut Stage) {
    stage.size = (640, 360);
    hire_looks(stage);
}

fn menu(stage: &mut Stage) {
    hire(stage);
    stage.scroll("Reports to", "Harness", "");
    stage.press("Harness");
}

fn settings(stage: &mut Stage) {
    hello(stage);
    stage.open_desk(1);
    stage.steps.push(SETTINGS);
}

fn settings_recording(stage: &mut Stage) {
    settings(stage);
    stage.press("Mic");
    stage.steps.push(Step::Hear("Test each change"));
}

fn fire(stage: &mut Stage) {
    settings(stage);
    stage.press("Fire...");
}

fn question(stage: &mut Stage) {
    stage.minute = 11;
    ada(stage);
    stage.sleep_job(1);
    let mut records = first_talk(stage);
    records.push(user("Wait for cancellation"));
    records.push(assistant("Partial answer"));
    stage.talk(1, records);
    let items: &[(&str, &[&str], bool)] = &[
        (
            "Which color do you want for the wall?",
            &["Blue", "Green", "Keep the old color"],
            true,
        ),
        ("Which wall?", &["North", "South"], false),
    ];
    stage.question(1, items);
    stage.open_desk(1);
}

fn away(stage: &mut Stage) {
    stage.hire(1, "Sleeper", 1);
    stage.hire(2, "Broken", 2);
    let status = "Saved provider session ID is missing or invalid";
    stage.away(2, AwayReason::StartFailed, status);
    stage.open_desk(2);
}

fn chat_empty(stage: &mut Stage) {
    stage.hire(1, "Ada", 7);
    stage.usage(1, None, PI_CAPACITY);
    stage.open_desk(7);
}

fn fill(stage: &mut Stage, percents: &[u64]) {
    stage.minute = 19;
    stage.hire(1, "Ada", 1);
    stage.sleep_job(1);
    let mut records = Vec::new();
    for (percent, number) in percents.iter().zip(1..) {
        stage.usage(1, Some(PI_CAPACITY * percent / 100), PI_CAPACITY);
        records.extend(turn(&format!("Fill the context to {percent}%"), number));
    }
    stage.talk(1, records);
    stage.open_desk(1);
}

fn context_75(stage: &mut Stage) {
    fill(stage, &[75]);
}

fn context_95(stage: &mut Stage) {
    fill(stage, &[75, 95]);
}

fn compacting(stage: &mut Stage) {
    fill(stage, &[75, 95]);
    stage
        .floor
        .change_agent(1, |agent| agent.summary.turn = TurnState::Compacting);
    let mut records = Vec::new();
    records.extend(turn("Fill the context to 75%", 1));
    records.extend(turn("Fill the context to 95%", 2));
    records.push(json!({"type": "tool", "name": "Compact context", "state": "running"}));
    stage.talk(1, records);
}

fn mark(stage: &mut Stage, minute: i64) {
    stage.minute = minute;
    for (id, name) in (1..).zip(["Mark", "Emma", "Zoe"]) {
        stage.hire(id, name, id as u8);
        if id > 1 {
            stage.report(id, 1);
        }
    }
}

fn every_tool() -> Vec<Value> {
    let task = json!({
        "id": 1, "title": "Draw the tool icons", "status": "in_progress", "assigned_to": 1,
        "description": "The icons need:\n\n- 16 x 16 pixels\n- `tool_icons.png` as the file",
    });
    let mut edit = tool(
        "edit",
        "done",
        json!({"path": "modules/office/office.c"}),
        text("Edited"),
    );
    edit["report"]["output"]["details"] = json!({"diff":
        "@@ -10,3 +10,3 @@\n int wide = 4;\n-int old_value = 1;\n+int new_value = 2;\n return wide;"});
    let input = json!({
        "title": "Draw the tool icons", "assigned_to": 1, "status": "in_progress",
        "description": task["description"],
    });
    let mut create = clanker("todo_create", input, task.clone());
    let list = json!({"tasks": [task], "progress": {"completed": 0, "total": 1}});
    let mut list = clanker("todo_list", json!({}), list);
    let job = json!({"job_id": 1, "state": "running", "command": "sleep"});
    create["preview"] = json!("Create to-do: Draw the tool icons");
    list["preview"] = json!("List project to-dos");
    vec![
        user("Use every tool"),
        tool(
            "read",
            "done",
            json!({"path": "modules/office/office_theme.c"}),
            text("#include <raylib.h>\n\nint main(void) {\n    return 0;\n}"),
        ),
        edit,
        tool(
            "bash",
            "failed",
            json!({"command": "make test-linux"}),
            text("tests/test_chat.py failed\n\nCommand exited with code 2"),
        ),
        create,
        list,
        clanker("background_start", json!({"argv": ["sleep", "60"]}), job),
        tool(
            "mcp__github__search_issues",
            "done",
            json!({"query": "crash"}),
            text("No issues"),
        ),
        notes(),
        assistant("pi turn 1: Use every tool"),
    ]
}

/// The conversation of the test of the tools. It ends with a memo.
fn tools(stage: &mut Stage) {
    mark(stage, 6);
    stage.sleep_job(1);
    stage.turns(1, 2);
    let answer =
        format!("pi turn 2: Clanker message #1 from agent #2\nSender name: Emma\n\n{MEMO}");
    let mut records = every_tool();
    records.push(json!({
        "type": "peer_in", "message": 1, "sender": "Emma", "recipient": "Mark", "text": MEMO,
        "state": "done",
    }));
    records.push(notes());
    records.push(assistant(&answer));
    stage.talk(1, records);
    stage.open_desk(1);
}

/// Open one call of the first turn.
fn open_tool(stage: &mut Stage, name: &'static str) {
    tools(stage);
    let steps = [
        Step::Reveal(GROUP),
        Step::Press(GROUP),
        Step::Reveal(name),
        Step::Press(name),
    ];
    stage.steps.extend(steps);
}

fn tool_edit(stage: &mut Stage) {
    open_tool(stage, "edit");
}

fn tool_shell(stage: &mut Stage) {
    open_tool(stage, "bash");
}

fn tool_todo_create(stage: &mut Stage) {
    // A call shows the size of its change after its card was open.
    open_tool(stage, "edit");
    let steps = [
        Step::Press("edit"),
        Step::Reveal("todo_create"),
        Step::Press("todo_create"),
    ];
    stage.steps.extend(steps);
}

fn tool_todo_list(stage: &mut Stage) {
    stage.stands = Some(stage.by_theme([MARK_RACK, MARK, MARK]));
    open_tool(stage, "todo_list");
}

fn tool_job(stage: &mut Stage) {
    stage.stands = Some(stage.by_theme([MARK_WALKS, MARK, MARK_RACK]));
    open_tool(stage, "background_start");
}

fn memo(stage: &mut Stage) {
    stage.stands = Some(stage.by_theme([MARK, MARK_RACK, MARK_RACK]));
    tools(stage);
    stage.move_to(CHAT.0, CHAT.1);
    for _ in 0..3 {
        stage.steps.push(Step::Wheel(WHEEL_UP));
    }
}

/// Ada and an agent that is an extra of the test.
fn times(stage: &mut Stage) {
    stage.stands = Some(ADA_TYPES_BOB);
    stage.minute = stage.by_theme([5, 21, 21]);
    stage.hire(1, "Ada", 1);
    stage.hire(2, "Bob", 2);
    stage.report(2, 1);
    stage.turns(1, 2);
    let mut records = vec![
        json!({
            "type": "peer_in", "message": 1, "sender": "Bob", "recipient": "Ada",
            "text": "Memo for Ada", "state": "done",
        }),
        notes(),
        assistant("pi turn 1: Clanker message #1 from agent #2\nSender name: Bob\n\nMemo for Ada"),
    ];
    records.extend(turn("What time is it?", 2));
    stage.talk(1, records);
    stage.open_desk(1);
}

fn times_memo(stage: &mut Stage) {
    times(stage);
    stage.stands = Some(stage.by_theme([ADA_BOB_RESTS, ADA_TYPES_BOB, ADA_TYPES_BOB]));
    stage.move_to(CHAT.0, CHAT.1);
    for _ in 0..6 {
        stage.steps.push(Step::Wheel(WHEEL_UP));
    }
}

const TEAM: [(&str, Harness, &str); 5] = [
    ("Mark", Harness::Pi, "test/gpt"),
    ("Emma", Harness::Claude, "test-opus"),
    ("Zoe", Harness::Agy, "gemini-4-neon"),
    ("Leo", Harness::Codex, "gpt-6.2-sol"),
    ("Mia", Harness::Copilot, "auto"),
];

/// The conversation of the test of the results.
fn results(stage: &Stage, count: usize) -> Vec<Value> {
    let folder = stage.by_theme(["5sr9mmah", "q_x8bgz7", "b27uuy81"]);
    let picture = format!("/tmp/office-results-{folder}/picture.png");
    let agents: Vec<Value> = (1..)
        .zip(&TEAM[..count])
        .map(|(id, (name, harness, model))| {
            let mut agent = json!({
                "agent_id": id, "name": name, "desk": id, "harness": harness.id(), "model_id": model,
                "state": if id == 1 { "active" } else { "idle" },
            });
            if id > 1 {
                agent["parent_id"] = json!(1);
            }
            agent
        })
        .collect();
    let prompt = format!("Share results of {picture}");
    let job = json!({"job_id": 1, "state": "running", "command": "sh"});
    let ended = json!({"job_id": 1, "state": "exited", "command": "sh", "exit_code": 3});
    let input = json!({"argv": ["sh", "-c", "exit 3"]});
    let end =
        "Clanker background job #1 exited (exit code 3). Use background_output to read its output.";
    let list = json!({"self_id": 1, "agents": agents});
    vec![
        user(&prompt),
        measured(
            clanker("list_agents", json!({}), list),
            stage.by_theme([1, 100, 100]),
        ),
        files("attach", std::slice::from_ref(&picture)),
        measured(clanker("background_start", input, job), 100),
        measured(
            clanker("background_list", json!({}), json!({"jobs": [ended]})),
            stage.by_theme([100, 100, 1]),
        ),
        files("preview", std::slice::from_ref(&picture)),
        notes(),
        assistant(&format!("pi turn 1: {prompt}")),
        json!({
            "type": "background", "job": 1, "title": "Background job #1: sh", "detail": "Exit code 3",
            "state": "failed",
        }),
        notes(),
        assistant(&format!("pi turn 2: {end}")),
    ]
}

fn result_team(stage: &mut Stage, count: usize) {
    stage.minute = 24;
    for (id, (name, harness, model)) in (1..).zip(&TEAM[..count]) {
        stage.hire(id, name, id as u8);
        stage.configure(id, *harness, model, harness.levels()[1]);
        if id > 1 {
            stage.report(id, 1);
        }
    }
    stage.turns(1, 2);
    stage.talk(1, results(stage, count));
    stage.open_desk(1);
}

fn copied(stage: &mut Stage) {
    result_team(stage, 2);
    stage.sleep_job(1);
    stage.turns(1, 3);
    let mut records = results(stage, 2);
    records.extend(every_tool());
    *records.last_mut().unwrap() = assistant("pi turn 3: Use every tool");
    stage.talk(1, records);
    stage.press("Copy");
}

/// Open one call of the results, and scroll down to its content.
fn open_result(stage: &mut Stage, name: &'static str) {
    result_team(stage, 5);
    let steps = [
        Step::Reveal(name),
        Step::Press(name),
        Step::Wheel(-WHEEL_UP),
    ];
    stage.steps.extend(steps);
}

fn directory(stage: &mut Stage) {
    open_result(stage, "list_agents");
}

fn printed(stage: &mut Stage) {
    result_team(stage, 2);
    stage.steps.push(Step::Reveal("1 file"));
}

fn job_output(stage: &mut Stage) {
    open_result(stage, "background_list");
}

/// Grace is Ada with another name.
fn grace(stage: &mut Stage) {
    stage.minute = stage.by_theme([5, 21, 21]);
    stage.hire(1, "Grace", 1);
    stage.threshold(1, 80_000);
    stage.turns(1, 1);
}

fn exec(stage: &mut Stage) {
    grace(stage);
    stage.talk(1, turn("Hello from the desk", 1).into());
    stage.open_desk(1);
    stage.press("bash");
}

fn many_calls() -> Vec<Value> {
    let mut records: Vec<Value> = turn("Hello from the desk", 1).into();
    records.push(user("Make many calls"));
    for i in 0..5 {
        let state = if i == 4 { "failed" } else { "done" };
        let input = json!({"command": format!("echo {i}")});
        let call = tool("bash", state, input, text(&format!("Output {i}")));
        records.push(measured(call, 1));
    }
    records.push(notes());
    records.push(assistant("pi turn 2: Make many calls"));
    records
}

fn group(stage: &mut Stage) {
    stage.stands = Some(stage.by_theme([ADA_TYPES, ADA_HIDDEN, ADA_HIDDEN]));
    grace(stage);
    stage.turns(1, 2);
    stage.talk(1, many_calls());
    stage.open_desk(1);
    // The test before opened and closed the first call.
    let steps = [
        Step::Reveal("bash"),
        Step::Press("bash"),
        Step::Press("bash"),
    ];
    stage.steps.extend(steps);
    stage.steps.push(Step::Reveal(GROUP));
    stage.steps.push(Step::Press(GROUP));
}

fn steer(stage: &mut Stage) {
    stage.stands = Some(stage.by_theme([ADA_RACK, ADA_HIDDEN, ADA_HIDDEN]));
    grace(stage);
    stage.turns(1, 2);
    stage.sleep_job(1);
    stage.turn(1);
    let mut records = many_calls();
    records.push(user("Wait for cancellation"));
    records.push(assistant("Partial answer"));
    stage.talk(1, records);
    stage.floor.set_draft(1, "Go left");
    stage.open_desk(1);
    stage.steps.push(Step::Hover("Send", ""));
}

fn question_single(stage: &mut Stage) {
    const UP: &[Stand] = &[walk(1, CORRIDOR, 135, Facing::Up)];
    const FAR: &[Stand] = &[walk(1, CORRIDOR, 212, Facing::Up)];
    stage.stands = Some(stage.by_theme([ADA_HIDDEN, UP, FAR]));
    grace(stage);
    stage.turns(1, 2);
    stage.sleep_job(1);
    let mut records = many_calls();
    records.push(user("Wait for cancellation"));
    records.push(assistant("Partial answer [Turn cancelled]"));
    records.push(user("Wait for cancellation"));
    records.push(assistant("Partial answer"));
    let at = (stage.hour * 60 + stage.minute) * 60;
    records
        .iter_mut()
        .for_each(|record| record["at"] = json!(at));
    let later = stage.by_theme([0, 0, 60]);
    let last = records.len() - 2;
    for record in &mut records[last..] {
        record["at"] = json!(at + later);
    }
    stage.floor.set_transcript(1, &records);
    stage.question(1, &[("Which color?", &["Red", "Blue"], true)]);
    stage.open_desk(1);
}

fn recording(stage: &mut Stage) {
    stage.stands = Some(stage.by_theme([ADA_HIDDEN, ADA_HIDDEN, ADA_CARRIES]));
    stage.hire(1, "Ada", 1);
    stage.usage(1, None, PI_CAPACITY);
    stage.open_desk(1);
    stage.press("Mic");
    stage.steps.push(Step::Hear("hello world"));
}

fn bob(stage: &mut Stage) {
    stage.minute = 19;
    stage.hire(1, "Ada", 1);
    stage.sleep_job(1);
    stage.hire(2, "Bob", 2);
    stage.report(2, 1);
    stage.configure(2, Harness::Claude, "test-opus", Thinking::Max);
    stage.usage(2, Some(60), 200_000);
    stage.turn(2);
    let records = vec![user("Wait for cancellation"), assistant("Partial answer")];
    stage.talk(2, records);
    stage.content();
    stage.open_desk(2);
}

fn settings_busy(stage: &mut Stage) {
    bob(stage);
    stage.steps.push(SETTINGS);
}

/// Write another text into the field of the threshold.
fn write_threshold(stage: &mut Stage, text: &'static str) {
    stage.press("Auto-compact at");
    stage.steps.extend([Step::Key(Key::KEY_BACKSPACE); 4]);
    stage.steps.push(Step::Text(text));
}

fn hire_filled(stage: &mut Stage) {
    stage.choices();
    stage.open_desk(1);
    stage.steps.push(Step::Text("Ada"));
    stage.choose("Avatar", "6");
    stage.scroll("Reports to", "Harness", "");
    stage.press("Harness");
    stage.choose("Choice", "Pi");
    stage.scroll("Harness", "Thinking", "Minimal");
    stage.choose("Thinking", "Minimal");
    stage.scroll("Model", "Skill", "todos");
    stage.choose("Skill", "todos");
    stage.steps.push(Step::Hover("Model", ""));
    stage.steps.push(Step::Wheel(FORM_START));
    stage.press("Preset");
    stage.choose("Choice", "Engineer");
    write_threshold(stage, "many");
    stage.press("Hire");
    write_threshold(stage, "90K");
    stage.press("Auto-claim to-dos");
}

fn settings_saved(stage: &mut Stage) {
    stage.choices();
    for (id, (name, (_, harness, model))) in (1..).zip(
        ["Ada", "claude", "agy", "codex", "copilot"]
            .iter()
            .zip(TEAM),
    ) {
        stage.hire(id, name, id as u8);
        stage.configure(id, harness, model, harness.levels()[1]);
        if id > 1 {
            stage.report(id, 1);
        }
    }
    stage.floor.change_agent(1, |agent| {
        agent.summary.avatar = Avatar::new(6).unwrap();
        agent.initial_prompt = "Lead the team.".into();
    });
    stage.threshold(1, 80_000);
    stage.open_desk(1);
    stage.steps.push(SETTINGS);
}

fn settings_small(stage: &mut Stage) {
    stage.size = (640, 332);
    stage.content();
    stage.hire(1, "Sleeper", 1);
    stage.configure(1, Harness::Pi, "test/other-gpt", Thinking::Minimal);
    stage.open_desk(1);
    stage.press("Settings");
    stage.press("Auto-compact at");
}

const HISTORY_BAR: f32 = 735.0;
const SCROLL_ROWS: usize = 30;

fn many_models(stage: &mut Stage) {
    let mut models = ModelCatalog::default();
    for harness in Harness::ALL {
        for i in 0..SCROLL_ROWS {
            let model = Model {
                id: format!("test/model-{i}"),
                label: format!("Model {i:02}"),
            };
            models.add(harness, model).unwrap();
        }
    }
    stage.settings.set_models(models);
    stage.prompts();
    let own: Vec<String> = (0..SCROLL_ROWS - 6).map(|i| format!("a-{i:02}")).collect();
    let mut ids: Vec<&str> = own.iter().map(String::as_str).collect();
    ids.extend(SKILLS);
    stage.settings.set_skills(&ids);
    stage.open_desk(2);
}

/// Hold a bar at its start, and move the pointer to the middle of the drag.
pub fn drag(stage: &mut Stage, x: f32, (top, bottom): (f32, f32)) {
    stage.steps.push(Step::Hold(x, top + 3.0));
    let middle = top + ((bottom - top) / 5.0).floor();
    stage.steps.push(Step::Point(x - 60.0, middle));
}

/// A click on the track of the conversation moves it to its start.
fn scroll_to_start(stage: &mut Stage) {
    stage.open_desk(1);
    stage.steps.push(Step::Hold(HISTORY_BAR, 220.0));
    stage.steps.push(Step::Release);
}

fn menu_up(stage: &mut Stage) {
    many_models(stage);
    stage.scroll("Reports to", "Model", "");
    stage.press("Model");
    drag(stage, 469.0, (115.0, 300.0));
}

fn scroll_skills(stage: &mut Stage) {
    many_models(stage);
    stage.scroll("Reports to", "Skill", "a-03");
    drag(stage, 733.0, (274.0, 372.0));
}

fn type_lines(stage: &mut Stage, end: Step) {
    for i in 0..SCROLL_ROWS {
        let text = format!("line {i}");
        stage.steps.extend(text.chars().map(Step::Type));
        stage.steps.push(end);
    }
}

fn scroll_instructions(stage: &mut Stage) {
    many_models(stage);
    stage.press("Instructions");
    type_lines(stage, Step::Key(Key::KEY_ENTER));
    stage.steps.push(Step::Hover("Reports to", ""));
    stage.steps.push(Step::Wheel(-WHEEL_UP));
    drag(stage, 732.0, (248.0, 349.0));
}

/// Ada printed many files.
fn scroll_chat(stage: &mut Stage) {
    let folder = stage.by_theme(["w30dh0ow", "sut5n56a", "0bxt0jke"]);
    stage.hire(1, "Ada", 1);
    stage.turns(1, 3);
    let paths: Vec<String> = (0..SCROLL_ROWS)
        .map(|i| format!("/tmp/clanker-chat-{folder}/workspace/file-{i:02}.txt"))
        .collect();
    let mut records: Vec<Value> = paths.chunks(10).map(|part| files("attach", part)).collect();
    for i in 0..3 {
        let prompt = format!("Line {i}\n\n{}", "- item\n".repeat(14));
        records.extend(turn(&prompt, i + 1));
    }
    stage.talk(1, records);
}

fn scroll_history(stage: &mut Stage) {
    stage.stands = Some(stage.by_theme([ADA_RESTS, ADA_RESTS, ADA_HIDDEN]));
    scroll_chat(stage);
    stage.open_desk(1);
    drag(stage, HISTORY_BAR, (217.0, 356.0));
}

fn scroll_draft(stage: &mut Stage) {
    stage.stands = Some(stage.by_theme([ADA_RESTS, ADA_RESTS, ADA_HIDDEN]));
    scroll_chat(stage);
    scroll_to_start(stage);
    type_lines(stage, Step::NewLine);
    drag(stage, 660.0, (288.0, 410.0));
}

fn scroll_question(stage: &mut Stage) {
    stage.stands = Some(stage.by_theme([ADA_RESTS, ADA_RESTS, ADA_HIDDEN]));
    scroll_chat(stage);
    scroll_to_start(stage);
    // The question makes the conversation smaller. Its scroll position counts from the end.
    stage.steps.push(Step::Change(|stage| {
        let question = format!("Which wall? {}", "A long question scrolls. ".repeat(60));
        stage.question(1, &[(&question, &["North", "South"], false)]);
    }));
    drag(stage, 738.0, (222.0, 326.0));
}

fn large(stage: &mut Stage) {
    stage.size = (1920, 1052);
    stage.minute = 14;
    stage.hire(1, "Ada", 1);
    stage.turns(1, 1);
    stage.talk(1, turn("Hello", 1).into());
    // The clock on the wall is behind the computer in the small pictures, but not here.
    stage.minute = 0;
    stage.open_desk(1);
}

const ADA_TYPES: &[Stand] = &[seat(1)];
const ADA_TYPES_BOB: &[Stand] = &[seat(1), lounge(2)];
const ADA_RESTS: &[Stand] = &[rest(1)];
const ADA: &[Stand] = &[lounge(1)];
const ADA_BOB: &[Stand] = &[lounge(1), lounge(2)];
const ADA_BOB_RESTS: &[Stand] = &[rest(1), lounge(2)];
const MARK: &[Stand] = &[lounge(1), lounge(2), lounge(3)];
const TEAM_IDLE: &[Stand] = &[lounge(1), lounge(2), lounge(3), lounge(4), lounge(5)];
/// This part of the room is behind the computer. The pictures do not show who is there.
const fn hidden(id: u32) -> Stand {
    walk(id, 480, 288, Facing::Down)
}

const CORRIDOR: i32 = 864;
const ADA_HIDDEN: &[Stand] = &[hidden(1)];
const ADA_CARRIES: &[Stand] = &[at(1, Pose::Unpack)];
const ADA_RACK: &[Stand] = &[rack(1)];
const MARK_RACK: &[Stand] = &[rack(1), lounge(2), lounge(3)];
const MARK_WALKS: &[Stand] = &[walk(1, CORRIDOR, 223, Facing::Down), lounge(2), lounge(3)];
const MIA_HIDDEN: &[Stand] = &[lounge(1), lounge(2), lounge(3), lounge(4), hidden(5)];
const BOB_SEAT: &[Stand] = &[lounge(1), seat(2)];

/// One scene for each theme. The table in `phases.rs` has the time.
macro_rules! themes {
    ($($name:literal, $build:expr, $stands:expr;)*) => {
        &[$(
            scene(concat!($name, "-warm-amber"), 0.0, $build, $stands),
            scene(concat!($name, "-phosphor-green"), 0.0, $build, $stands),
            scene(concat!($name, "-retro-90s"), 0.0, $build, $stands),
        )*]
    };
}
pub(crate) use themes;

/// They are new in version 2.
pub const FORM_SCENES: &[Scene] = themes! {
    "v2-hire-looks", hire_looks, TEAM_IDLE;
    "v2-hire-looks-small", hire_looks_small, TEAM_IDLE;
    "v2-settings", settings, ADA;
    "v2-settings-recording", settings_recording, ADA;
};

pub const COMPUTER_SCENES: &[Scene] = themes! {
    "computer-away", away, ADA_BOB;
    "computer-btw", btw, ADA_RESTS;
    "computer-btw-open", btw_open, ADA_RESTS;
    "computer-chat-empty", chat_empty, ADA;
    "computer-compacting", compacting, ADA_RESTS;
    "computer-context-75", context_75, ADA;
    "computer-context-95", context_95, ADA_RESTS;
    "computer-copied", copied, ADA_BOB;
    "computer-draft", draft, ADA_RESTS;
    "computer-fire", fire, ADA_RESTS;
    "computer-hire", hire, ADA_RESTS;
    "computer-hire-filled", hire_filled, &[];
    "computer-memo", memo, MARK;
    "computer-menu", menu, ADA_RESTS;
    "computer-menu-up", menu_up, &[];
    "computer-question", question, ADA_RESTS;
    "computer-question-single", question_single, ADA;
    "computer-recording", recording, ADA;
    "computer-scroll-draft", scroll_draft, ADA_RESTS;
    "computer-scroll-history", scroll_history, ADA_RESTS;
    "computer-scroll-instructions", scroll_instructions, &[];
    "computer-scroll-question", scroll_question, ADA_RESTS;
    "computer-scroll-skills", scroll_skills, &[];
    "computer-settings", settings, ADA_RESTS;
    "computer-settings-busy", settings_busy, BOB_SEAT;
    "computer-settings-saved", settings_saved, TEAM_IDLE;
    "computer-settings-small", settings_small, ADA;
    "computer-steer", steer, ADA_HIDDEN;
    "computer-stop", bob, BOB_SEAT;
    "computer-times", times, ADA_BOB_RESTS;
    "computer-times-memo", times_memo, ADA_BOB_RESTS;
    "computer-tool-directory", directory, MIA_HIDDEN;
    "computer-tool-edit", tool_edit, MARK;
    "computer-tool-exec", exec, ADA;
    "computer-tool-files", printed, ADA_BOB;
    "computer-tool-group", group, ADA_RESTS;
    "computer-tool-job", tool_job, MARK;
    "computer-tool-job-output", job_output, TEAM_IDLE;
    "computer-tool-shell", tool_shell, MARK;
    "computer-tool-todo-create", tool_todo_create, MARK;
    "computer-tool-todo-list", tool_todo_list, MARK;
};

pub const LARGE: Scene = scene("large-computer", 0.0, large, ADA_TYPES);
