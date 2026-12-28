//! The MCP server over real connections, with a fake floor and an external machine.

use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use office_core::agent::AgentState;
use office_core::content::Skill;
use office_core::event::Activity;
use office_core::harness::{Harness, Thinking};
use office_core::host::{
    AgentEdit, AgentEntry, FloorHost, MailDraft, MailTarget, PresentKind, TicketResult, WorkAction,
    WorkStatus,
};
use office_core::ids::{
    AgentId, FileId, FloorId, JobId, MachineId, MailId, MessageId, QuestionId, TicketId, TodoId,
};
use office_core::job::{JobOutput, JobState, JobView};
use office_core::machine::MachineStatus;
use office_core::mail::{MailAuthor, MailForm, MailList};
use office_core::printer::{FileList, FileOwner, FileView, PrinterView, StoredFile};
use office_core::question::QuestionItem;
use office_core::state::{Folders, sha256_hex};
use office_core::ticket::{NewAttachment, TicketForm, TicketList, TicketSource};
use office_core::todo::{TodoChange, TodoTree};
use office_core::work::WorkRecord;
use office_harnesses::environment::Environment;
use office_machines::builtin::{self, id};
use office_machines::{MachineOptions, Machines, TrustStore};
use office_mcp::Server;
use serde_json::{Value, json};
use tempfile::TempDir;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;
use tokio::runtime::Handle;
use tokio::task::JoinHandle;

const LIMIT: Duration = Duration::from_secs(10);
const TOKEN: &str = "Bearer agent-one";
/// The new parts of the instructions are between these texts.
const NEW_INSTRUCTIONS: [&str; 2] = ["The user writes tickets", "Parallelize independent work"];

/// A floor that remembers its calls.
#[derive(Default)]
struct FakeFloor {
    waiting: Mutex<bool>,
    revoked: Mutex<bool>,
    todos: Mutex<TodoTree>,
    tickets: Mutex<TicketList>,
    mails: Mutex<MailList>,

    calls: Mutex<Vec<String>>,
    activities: Mutex<Vec<Activity>>,
    output: Mutex<String>,
}

fn agent(id: u32) -> AgentId {
    AgentId::new(id).unwrap()
}

impl FakeFloor {
    fn record(&self, call: String) {
        self.calls.lock().unwrap().push(call);
    }

    fn job(id: JobId) -> JobView {
        JobView {
            id,
            state: JobState::Running,
            argv: vec!["make".into(), "all tests".into()],
            error: None,
            exit_code: None,
            started_at: Some(1),
            ended_at: None,
            duration_ms: Some(5),
            output_revision: 1,
        }
    }
}

impl FloorHost for FakeFloor {
    fn floor(&self) -> FloorId {
        FloorId::FIRST
    }
    fn authenticate(&self, authorization: &str) -> Option<AgentId> {
        (authorization == TOKEN && !*self.revoked.lock().unwrap()).then(|| agent(1))
    }
    fn tools_listed(&self, agent: AgentId, version: u64) {
        self.record(format!("listed {agent} {version}"));
    }
    fn agents(&self) -> Vec<AgentEntry> {
        vec![AgentEntry {
            agent_id: agent(1),
            parent_id: None,
            name: "Ada".into(),
            harness: Harness::Pi,
            provider: Some("openai".into()),
            model_id: "gpt".into(),
            thinking: Thinking::High,
            state: AgentState::Active,
            away_reason: None,
            away_until: None,
        }]
    }
    fn is_waiting(&self, _: AgentId) -> bool {
        *self.waiting.lock().unwrap()
    }
    fn skills(&self, _: AgentId) -> Result<Vec<Skill>, String> {
        Ok(vec![Skill {
            id: "review".parse().unwrap(),
            description: "Review code".into(),
            text: "Read it.".into(),
        }])
    }
    fn send_message(
        &self,
        _: AgentId,
        recipient: AgentId,
        text: String,
        reply_to: Option<MessageId>,
    ) -> Result<MessageId, String> {
        if recipient != agent(2) {
            return Err("Unknown agent".into());
        }
        self.record(format!("send {text} {reply_to:?}"));
        Ok(MessageId::new(7).unwrap())
    }
    fn edit_agent(&self, _: AgentId, target: AgentId, edit: AgentEdit) -> Result<(), String> {
        self.record(format!("edit {target} {:?} {:?}", edit.name, edit.harness));
        Ok(())
    }
    fn present_files(
        &self,
        _: AgentId,
        kind: PresentKind,
        paths: Vec<PathBuf>,
    ) -> Result<Vec<FileView>, String> {
        self.record(format!("present {kind:?} {paths:?}"));
        let printer = self.printer();
        Ok(printer.newest().into_iter().cloned().collect())
    }
    /// The printer has the file of the ticket #1.
    fn printer(&self) -> Arc<PrinterView> {
        let mut files = FileList::default();
        files.add(StoredFile {
            id: FileId::FIRST,
            name: "a.png".into(),
            size: 3,
            hash: sha256_hex(b"png"),
            owner: FileOwner::User,
            at: 1,
            path: None,
            kept: false,
            dangling_since: None,
        });
        let tickets = self.tickets();
        Arc::new(PrinterView::new(
            &files,
            &tickets,
            &self.mails(),
            Path::new("/files"),
        ))
    }
    fn ask_user(&self, _: AgentId, items: Vec<QuestionItem>) -> Result<QuestionId, String> {
        self.record(format!("ask {}", items.len()));
        Ok(QuestionId::FIRST)
    }
    fn todos(&self) -> Arc<TodoTree> {
        Arc::new(self.todos.lock().unwrap().clone())
    }
    fn change_todos(
        &self,
        _: AgentId,
        change: TodoChange,
    ) -> Result<(Arc<TodoTree>, Option<TodoId>), String> {
        let mut todos = self.todos.lock().unwrap();
        let id = todos.apply(change).map_err(|error| error.to_string())?;
        Ok((Arc::new(todos.clone()), id))
    }
    fn attach_to_todo(
        &self,
        _agent: AgentId,
        _change: TodoChange,
        _file_ids: Vec<FileId>,
        _paths: Vec<std::path::PathBuf>,
    ) -> Result<(Arc<TodoTree>, Option<TodoId>), String> {
        Err("The test floor does not copy files.".into())
    }

    fn work(&self, _: AgentId, todo: TodoId, action: WorkAction) -> Result<WorkStatus, String> {
        self.record(format!("work {todo} {action:?}"));
        let work = WorkRecord::new("todo-1".into(), "main".into(), "a".repeat(40));
        Ok(WorkStatus::new(work, Some("/copy".into())))
    }
    fn tickets(&self) -> Arc<TicketList> {
        Arc::new(self.tickets.lock().unwrap().clone())
    }

    fn finish_ticket(
        &self,
        agent: AgentId,
        ticket: TicketId,
        result: TicketResult,
    ) -> Result<Arc<TicketList>, String> {
        let todos = self.todos.lock().unwrap();
        let mut tickets = self.tickets.lock().unwrap();
        match result {
            TicketResult::Plan(linked) => tickets.plan(ticket, agent, linked, &todos, 3),
            TicketResult::Decline(reason) => tickets.decline(ticket, agent, reason, None, 3),
        }
        .map_err(|error| error.to_string())?;
        Ok(Arc::new(tickets.clone()))
    }
    fn mails(&self) -> Arc<MailList> {
        Arc::new(self.mails.lock().unwrap().clone())
    }
    fn send_mail(
        &self,
        id: AgentId,
        target: MailTarget,
        draft: MailDraft,
    ) -> Result<(Arc<MailList>, MailId), String> {
        self.record(format!("mail {:?}", draft.paths));
        let author = MailAuthor::Agent {
            id,
            name: "Ada".into(),
        };
        let file = |_| NewAttachment::from_file("/a.png".into(), &[]);
        let form = MailForm {
            body: draft.body,
            attach: draft.files.iter().map(file).collect(),
            needs_answer: draft.needs_answer,
        };
        let mut mails = self.mails.lock().unwrap();
        let sent = match target {
            MailTarget::New { subject, topic } => {
                mails.send(subject, topic, form, draft.files, author, 4)
            }
            MailTarget::Reply(id) => mails.reply(id, form, draft.files, author, 5).map(|()| id),
        };
        let id = sent.map_err(|error| error.to_string())?;
        Ok((Arc::new(mails.clone()), id))
    }
    fn start_job(
        &self,
        _: AgentId,
        request: office_core::rack::AgentJobRequest,
        todo: Option<TodoId>,
    ) -> Result<JobView, String> {
        let todo = todo.map_or_else(String::new, |todo| format!(" to-do {todo}"));
        self.record(format!(
            "job {:?} {}{todo}",
            request.argv, request.timeout_seconds
        ));
        Ok(Self::job(JobId::FIRST))
    }
    fn jobs(&self, _: AgentId) -> Vec<JobView> {
        vec![Self::job(JobId::FIRST)]
    }
    fn job_output(&self, _: AgentId, job: JobId) -> Result<(JobView, JobOutput), String> {
        let output = JobOutput {
            text: self.output.lock().unwrap().clone(),
            truncated: false,
            revision: 1,
        };
        Ok((Self::job(job), output))
    }
    fn stop_job(&self, _: AgentId, job: JobId) -> Result<JobView, String> {
        Ok(Self::job(job))
    }
    fn remove_job(&self, _: AgentId, _: JobId) -> Result<(), String> {
        Err("Stop the background job first.".into())
    }
    fn activity(&self, _: AgentId, activity: Activity) {
        self.activities.lock().unwrap().push(activity);
    }
}

struct Office {
    folder: TempDir,
    floor: Arc<FakeFloor>,
    machines: Arc<Machines>,
    url: String,
    task: JoinHandle<()>,
}

impl Drop for Office {
    fn drop(&mut self) {
        self.task.abort();
    }
}

async fn within<T>(future: impl Future<Output = T>) -> T {
    tokio::time::timeout(LIMIT, future).await.expect("too slow")
}

impl Office {
    async fn new() -> Self {
        let folder = tempfile::tempdir().unwrap();
        for name in ["project/.office", "fake"] {
            fs::create_dir_all(folder.path().join(name)).unwrap();
        }
        let mut environment = Environment::default();
        environment.set("PATH", std::env::var_os("PATH").unwrap());
        environment.set("FAKE_STATE", folder.path().join("fake"));
        let machines = Arc::new(Machines::new(MachineOptions {
            project: folder.path().join("project"),
            trust: TrustStore::new(Folders::new(
                folder.path().join("state"),
                folder.path().join("config"),
            )),
            environment,
            runtime: Handle::current(),
            notify: Arc::new(|_| {}),
        }));
        let floor = Arc::new(FakeFloor::default());
        let server = Server::bind().await.unwrap();
        let url = server.url();
        let host: Arc<dyn FloorHost> = Arc::<FakeFloor>::clone(&floor);
        let task = tokio::spawn(server.serve(host, Arc::clone(&machines)));
        Self {
            folder,
            floor,
            machines,
            url,
            task,
        }
    }

    fn address(&self) -> &str {
        self.url
            .strip_prefix("http://")
            .unwrap()
            .strip_suffix("/mcp")
            .unwrap()
    }

    async fn connect(&self, text: &[u8]) -> TcpStream {
        let mut stream = TcpStream::connect(self.address()).await.unwrap();
        stream.write_all(text).await.unwrap();
        stream
    }

    /// The complete answer to one request.
    async fn raw(&self, text: &[u8]) -> String {
        let mut stream = self.connect(text).await;
        let mut answer = Vec::new();
        within(stream.read_to_end(&mut answer)).await.unwrap();
        String::from_utf8(answer).unwrap()
    }

    async fn post(&self, body: &str) -> String {
        let head = format!(
            "POST /mcp HTTP/1.1\r\nHost: {}\r\nAuthorization: {TOKEN}\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n",
            self.address(),
            body.len()
        );
        self.raw(format!("{head}{body}").as_bytes()).await
    }

    async fn json(&self, body: &str) -> Value {
        let answer = self.post(body).await;
        let (head, body) = answer.split_once("\r\n\r\n").unwrap();
        assert!(head.starts_with("HTTP/1.1 200 OK"), "{answer}");
        serde_json::from_str(body).unwrap()
    }

    async fn rpc(&self, method: &str, params: Value) -> Value {
        let message = json!({"jsonrpc": "2.0", "id": 1, "method": method, "params": params});
        self.json(&message.to_string()).await
    }

    async fn call(&self, tool: &str, arguments: Value) -> Value {
        let params = json!({"name": tool, "arguments": arguments});
        let answer = self.rpc("tools/call", params).await;
        assert!(answer["error"].is_null(), "{answer}");
        answer["result"].clone()
    }

    async fn data(&self, tool: &str, arguments: Value) -> Value {
        let result = self.call(tool, arguments).await;
        assert!(result["isError"].is_null(), "{result}");
        let data = result["structuredContent"].clone();
        assert_eq!(result["content"][0]["text"], data.to_string());
        data
    }

    async fn error(&self, tool: &str, arguments: Value) -> String {
        let result = self.call(tool, arguments).await;
        assert_eq!(result["isError"], true, "{result}");
        result["content"][0]["text"].as_str().unwrap().to_owned()
    }

    async fn open_machine(&self) {
        let project = self.folder.path().join("project");
        fs::write(
            project.join("machine.py"),
            include_str!("../../office-machines/tests/fixtures/machine.py"),
        )
        .unwrap();
        let machine = json!({"id": "tests", "command": "python3", "args": ["machine.py"]});
        fs::write(
            project.join(".office/machines.json"),
            json!({"version": 1, "machines": [machine]}).to_string(),
        )
        .unwrap();
        self.machines.open();
        let id: MachineId = "tests".parse().unwrap();
        let hash = within(async {
            loop {
                let view = self.machines.view().machines.into_iter().nth(id::ALL.len());
                if let Some(approval) = view.and_then(|view| view.approval) {
                    return approval.hash;
                }
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        })
        .await;
        self.machines.approve(&id, &hash).unwrap();
        within(async {
            while self.machines.view().machines[id::ALL.len()].status != MachineStatus::Ready {
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        })
        .await;
    }
}

#[tokio::test]
async fn http_errors_have_their_status() {
    let office = Office::new().await;
    let host = office.address().to_owned();
    let head = |more: &str| {
        format!(
            "POST /mcp HTTP/1.1\r\nHost: {host}\r\nContent-Type: application/json\r\n{more}\r\n"
        )
    };
    let good = format!("Authorization: {TOKEN}\r\nContent-Length: 2\r\n");
    for (request, status) in [
        (head("Content-Length: 2\r\n") + "{}", "401 Unauthorized"),
        (
            head("Authorization: Bearer other\r\nContent-Length: 2\r\n") + "{}",
            "401 Unauthorized",
        ),
        (head(&good) + "{} ", "400 Bad Request"),
        (
            head(&format!("{good}Origin: null\r\n")) + "{}",
            "400 Bad Request",
        ),
        (
            head("Content-Length: 16777217\r\n"),
            "413 Content Too Large",
        ),
        (head(""), "411 Length Required"),
        (
            format!("GET /mcp HTTP/1.1\r\nHost: {host}\r\n\r\n"),
            "405 Method Not Allowed",
        ),
        (
            format!("GET /x HTTP/1.1\r\nHost: {host}\r\n\r\n"),
            "404 Not Found",
        ),
        (
            head(&format!("X: {}\r\n", "x".repeat(9000))),
            "431 Request Header Fields Too Large",
        ),
    ] {
        let answer = office.raw(request.as_bytes()).await;
        assert!(
            answer.starts_with(&format!("HTTP/1.1 {status}\r\n")),
            "{status}: {answer}"
        );
        assert!(answer.contains("\r\nConnection: close\r\n"));
        assert_eq!(
            answer.contains("WWW-Authenticate: Bearer"),
            status.starts_with("401")
        );
        assert_eq!(answer.contains("Allow: POST"), status.starts_with("405"));
        if status.starts_with("413") {
            assert!(answer.ends_with("The request body is larger than the limit of 16 MiB."));
        }
    }
    assert!(office.floor.calls.lock().unwrap().is_empty());
}

#[tokio::test]
async fn a_request_can_come_in_parts() {
    let office = Office::new().await;
    let body = r#"{"jsonrpc":"2.0","id":"a","method":"ping"}"#;
    let request = format!(
        "POST /mcp HTTP/1.1\r\nHost: {}\r\nAuthorization: {TOKEN}\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{body}",
        office.address(),
        body.len()
    );
    let mut stream = office.connect(b"").await;
    for part in request.as_bytes().chunks(7) {
        stream.write_all(part).await.unwrap();
        stream.flush().await.unwrap();
        tokio::task::yield_now().await;
    }
    let mut answer = String::new();
    within(stream.read_to_string(&mut answer)).await.unwrap();
    assert!(answer.ends_with(r#"{"jsonrpc":"2.0","id":"a","result":{}}"#));
}

#[tokio::test]
async fn json_rpc_errors_have_their_code() {
    let office = Office::new().await;
    let deep = format!(
        r#"{{"jsonrpc":"2.0","id":1,"method":"ping","params":{{"a":{}{}}}}}"#,
        "[".repeat(16),
        "]".repeat(16)
    );
    for (body, id, code, message) in [
        ("{", Value::Null, -32700, "Parse error"),
        (deep.as_str(), Value::Null, -32700, "Parse error"),
        ("[]", Value::Null, -32600, "Invalid request"),
        (
            r#"{"id":1,"method":"ping"}"#,
            Value::Null,
            -32600,
            "Invalid request",
        ),
        (
            r#"{"jsonrpc":"2.0","id":1.5,"method":"ping"}"#,
            Value::Null,
            -32600,
            "Invalid request",
        ),
        (
            r#"{"jsonrpc":"2.0","id":"","method":"ping"}"#,
            Value::Null,
            -32600,
            "Invalid request",
        ),
        (
            r#"{"jsonrpc":"2.0","id":1,"method":""}"#,
            Value::Null,
            -32600,
            "Invalid request",
        ),
        (
            r#"{"jsonrpc":"2.0","id":1,"method":"ping","params":[]}"#,
            json!(1),
            -32602,
            "Invalid params",
        ),
        (
            r#"{"jsonrpc":"2.0","id":"x","method":"nope"}"#,
            json!("x"),
            -32601,
            "Method not found",
        ),
        (
            r#"{"jsonrpc":"2.0","id":2,"method":"initialize"}"#,
            json!(2),
            -32602,
            "Invalid protocol version",
        ),
        (
            r#"{"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"create_agent"}}"#,
            json!(2),
            -32602,
            "Invalid tool name or arguments",
        ),
        (
            r#"{"jsonrpc":"2.0","id":2,"method":"tools/call"}"#,
            json!(2),
            -32602,
            "Invalid tool name or arguments",
        ),
    ] {
        let answer = office.json(body).await;
        let expected =
            json!({"jsonrpc": "2.0", "id": id, "error": {"code": code, "message": message}});
        assert_eq!(answer, expected, "{body}");
    }
    let notice = |method: &str| format!(r#"{{"jsonrpc":"2.0","method":"{method}"}}"#);
    let answer = office.post(&notice("notifications/initialized")).await;
    assert!(answer.starts_with("HTTP/1.1 202 Accepted\r\nContent-Length: 0\r\n"));
    let answer = office.post(&notice("tools/call")).await;
    assert!(answer.starts_with("HTTP/1.1 400 "));
}

#[tokio::test]
async fn the_c_office_has_the_same_texts() {
    let office = Office::new().await;
    let expected: Value = serde_json::from_str(include_str!("office_tools.json")).unwrap();
    let tools = office.rpc("tools/list", json!({})).await["result"]["tools"].clone();
    let (new, tools): (Vec<Value>, Vec<Value>) =
        tools.as_array().unwrap().iter().cloned().partition(|tool| {
            let name = tool["name"].as_str().unwrap();
            ["ticket_", "mail_", "work_"]
                .iter()
                .any(|start| name.starts_with(start))
        });
    // These tools now have separate schema coverage for to-do metadata.
    let unchanged = |tool: &Value| {
        !matches!(
            tool["name"].as_str(),
            Some(builtin::TODO_CREATE | builtin::TODO_UPDATE | builtin::TODO_LIST)
        )
    };
    let text = |tools: &[Value]| {
        let tools: Vec<_> = tools.iter().filter(|tool| unchanged(tool)).collect();
        serde_json::to_string_pretty(&tools).unwrap()
    };
    assert_eq!(text(&tools), text(expected["tools"].as_array().unwrap()));
    // The C version has no tickets, no mails and no work.
    let names: Vec<_> = new.iter().map(|tool| tool["name"].as_str()).collect();
    let known = [
        builtin::WORK_START,
        builtin::WORK_GET,
        builtin::WORK_UPDATE,
        builtin::WORK_SUBMIT,
        builtin::WORK_REPLY,
        builtin::WORK_COMMENT,
        builtin::WORK_SEND_BACK,
        builtin::WORK_APPROVE,
        builtin::TICKET_LIST,
        builtin::TICKET_GET,
        builtin::TICKET_PLAN,
        builtin::TICKET_DECLINE,
        builtin::MAIL_SEND,
        builtin::MAIL_LIST,
        builtin::MAIL_GET,
        builtin::MAIL_REPLY,
    ];
    assert_eq!(names, known.map(Some));
    for tool in &new {
        let name = tool["name"].as_str().unwrap();
        let reads = name.ends_with("_list") || name.ends_with("_get");
        let read_only = &tool["annotations"]["readOnlyHint"];
        assert_eq!(read_only == &json!(true), reads, "{name}");
    }
    for (asked, version) in [("2025-03-26", "2025-03-26"), ("2030-01-01", "2025-11-25")] {
        let params = json!({"protocolVersion": asked, "capabilities": {}});
        let mut result = office.rpc("initialize", params).await["result"].clone();
        let instructions = result["instructions"].as_str().unwrap();
        let [start, end] = NEW_INSTRUCTIONS.map(|text| instructions.find(text).unwrap());
        let old = format!("{}{}", &instructions[..start], &instructions[end..]);
        result["instructions"] = json!(old);
        assert_eq!(
            result,
            json!({
                "protocolVersion": version,
                "instructions": expected["instructions"],
                "capabilities": {"tools": {"listChanged": true}},
                "serverInfo": {"name": "clanker", "version": "1.0.0"},
            })
        );
    }
    assert_eq!(*office.floor.calls.lock().unwrap(), ["listed 1 0"]);
}

#[tokio::test]
async fn the_core_tools_work() {
    let office = Office::new().await;
    assert_eq!(
        office.data("list_agents", json!({})).await,
        json!({"self_id": 1, "agents": [{
            "agent_id": 1, "name": "Ada", "harness": "pi", "provider": "openai", "model_id": "gpt",
            "thinking": "high", "state": "active",
        }]})
    );
    assert_eq!(
        office.data("list_skills", json!({})).await,
        json!({"skills": [
            {"id": "review", "name": "review", "description": "Review code", "playbook": "Read it."}
        ]})
    );
    let message = json!({"agent_id": 2, "message": "Hi", "reply_to": 3});
    assert_eq!(
        office.data("send_message", message).await,
        json!({"message_id": 7, "state": "queued"})
    );
    let edit = json!({"agent_id": 2, "name": "Bob", "harness": "claude"});
    assert_eq!(
        office.data("edit_agent", edit).await,
        json!({"agent_id": 2, "state": "edited"})
    );
    let questions = json!({"questions": [{"question": "Which?", "options": ["a", "b"]}]});
    assert_eq!(
        office.data("ask_user", questions).await,
        json!({"question_id": 1, "state": "waiting_for_user"})
    );
    let calls = office.floor.calls.lock().unwrap().clone();
    assert!(calls[0].starts_with("send Hi Some("));
    assert_eq!(calls[2], "ask 1");
    let activities = office.floor.activities.lock().unwrap().clone();
    assert_eq!(activities.len(), 2);
    assert!(matches!(activities[1], Activity::AskUser));
}

#[tokio::test]
async fn an_agent_can_plan_or_decline_only_its_ticket() {
    let office = Office::new().await;
    let id = |number| TicketId::new(number).unwrap();
    {
        let mut tickets = office.floor.tickets.lock().unwrap();
        for title in ["One", "Two", "Three"] {
            let id = tickets.next_id(None).unwrap();
            let form = TicketForm {
                title: title.into(),
                body: "Text".into(),
                attach: vec![NewAttachment::from_file("/a.png".into(), &[])],
                ..TicketForm::default()
            };
            let files = vec![FileId::FIRST];
            tickets
                .create(id, form, files, TicketSource::user(), 1)
                .unwrap();
        }
        tickets.give(id(1), agent(1), 2).unwrap();
        tickets.give(id(2), agent(2), 2).unwrap();
    }
    office.data("todo_create", json!({"title": "Work"})).await;
    let not_yours = "Only the agent that has this ticket now can plan or decline it.";
    let not_found = "Ticket not found in this project.";
    for (tool, arguments, expected) in [
        ("ticket_list", json!({"status": "open"}), "Invalid status"),
        ("ticket_list", json!({"state": "new"}), "\"state\""),
        ("ticket_get", json!({}), "Missing id."),
        ("ticket_get", json!({"id": 0}), "id"),
        ("ticket_get", json!({"id": 9}), not_found),
        ("ticket_plan", json!({"id": 1}), "Missing todo_ids."),
        ("ticket_plan", json!({"id": 1, "todo_ids": 1}), "todo_ids"),
        ("ticket_plan", json!({"id": 1, "todo_ids": []}), "todo_ids"),
        (
            "ticket_plan",
            json!({"id": 1, "todo_ids": [1, 1]}),
            "to-do #1 is there more than one time",
        ),
        (
            "ticket_plan",
            json!({"id": 1, "todo_ids": [1, 7]}),
            "Invalid todo_ids: to-do #7 not found in this project.",
        ),
        ("ticket_plan", json!({"id": 2, "todo_ids": [1]}), not_yours),
        ("ticket_plan", json!({"id": 3, "todo_ids": [1]}), not_yours),
        ("ticket_plan", json!({"id": 9, "todo_ids": [1]}), not_found),
        ("ticket_decline", json!({"id": 1}), "Missing reason."),
        ("ticket_decline", json!({"id": 1, "reason": ""}), "reason"),
        (
            "ticket_decline",
            json!({"id": 2, "reason": "No."}),
            not_yours,
        ),
    ] {
        let error = office.error(tool, arguments.clone()).await;
        assert!(error.contains(expected), "{tool} {arguments}: {error}");
    }

    let path = Path::new("/files").join("1-a.png");
    let ticket = office.data("ticket_get", json!({"id": 1})).await;
    assert_eq!(
        ticket,
        json!({"id": 1, "title": "One", "status": "planning", "source": "User", "handler_id": 1,
            "created_at": 1, "body": "Text", "attachments": [{"name": "a.png", "file_id": 1, "path": path}]})
    );
    let file = json!({"id": 1, "name": "a.png", "path": path, "size": 3, "source": "user",
        "added_at": 1, "ticket_ids": [1, 2, 3]});
    let list = office.data("printer_list", json!({})).await;
    assert_eq!(list, json!({"files": [file]}));
    let found = office.data("printer_get", json!({"id": 1})).await;
    assert_eq!(
        (&found["path"], &found["kept"]),
        (&json!(path), &json!(false))
    );
    let presented = office
        .data("attach_files", json!({"paths": ["a.png"]}))
        .await;
    let file = json!({"id": 1, "name": "a.png", "path": path});
    assert_eq!(presented, json!({"state": "presented", "files": [file]}));
    let planned = office
        .data("ticket_plan", json!({"id": 1, "todo_ids": [1]}))
        .await;
    assert_eq!(planned["status"], "planned");
    assert_eq!(planned["todo_ids"], json!([1]));
    let new = office.data("ticket_list", json!({"status": "new"})).await;
    assert_eq!(new["tickets"].as_array().unwrap().len(), 1);
    assert_eq!(
        office
            .error("ticket_decline", json!({"id": 1, "reason": "Late."}))
            .await,
        not_yours
    );
}

#[tokio::test]
async fn an_agent_writes_mails_and_reads_them() {
    let office = Office::new().await;
    for (tool, arguments, expected) in [
        ("mail_send", json!({"body": "x"}), "Missing subject."),
        ("mail_send", json!({"subject": "x"}), "Missing body."),
        ("mail_send", json!({"subject": "x", "body": " "}), "body"),
        (
            "mail_send",
            json!({"subject": "a\nb", "body": "x"}),
            "Invalid subject",
        ),
        (
            "mail_send",
            json!({"subject": "x", "body": "x", "ticket_id": 1, "todo_id": 1}),
            "Use only one of ticket_id and todo_id.",
        ),
        (
            "mail_send",
            json!({"subject": "x", "body": "x", "needs_answer": "yes"}),
            "needs_answer",
        ),
        (
            "mail_send",
            json!({"subject": "x", "body": "x", "paths": [""]}),
            "paths, item 1",
        ),
        (
            "mail_reply",
            json!({"id": 9, "body": "x"}),
            "Mail not found in this project.",
        ),
        (
            "mail_reply",
            json!({"id": 1, "body": "x", "subject": "x"}),
            "\"subject\"",
        ),
        ("mail_get", json!({"id": 9}), "Mail not found"),
        ("mail_list", json!({"ticket_id": 0}), "ticket_id"),
    ] {
        let error = office.error(tool, arguments.clone()).await;
        assert!(error.contains(expected), "{tool} {arguments}: {error}");
    }
    let mail = json!({"subject": "Which?", "body": "CSV or PDF?", "ticket_id": 1,
        "needs_answer": true, "file_ids": [1], "paths": ["b.png"]});
    let entry = json!({"id": 1, "subject": "Which?", "ticket_id": 1, "agent_id": 1,
        "agent_name": "Ada", "updated_at": 4, "needs_answer": true});
    assert_eq!(office.data("mail_send", mail).await, entry);
    let calls = office.floor.calls.lock().unwrap().clone();
    assert_eq!(calls.last().unwrap(), "mail [\"b.png\"]");
    let list = office.data("mail_list", json!({"ticket_id": 1})).await;
    assert_eq!(list, json!({"mails": [entry]}));
    let none = office.data("mail_list", json!({"ticket_id": 2})).await;
    assert_eq!(none, json!({"mails": []}));
    let reply = json!({"id": 1, "body": "And this."});
    let updated = office.data("mail_reply", reply).await;
    assert_eq!(updated["updated_at"], 5);
    let path = Path::new("/files").join("1-a.png");
    let full = office.data("mail_get", json!({"id": 1})).await;
    assert_eq!(
        full["messages"],
        json!([
            {"from": "agent", "agent_id": 1, "agent_name": "Ada", "at": 4, "body": "CSV or PDF?",
                "needs_answer": true,
                "attachments": [{"name": "a.png", "file_id": 1, "path": path}]},
            {"from": "agent", "agent_id": 1, "agent_name": "Ada", "at": 5, "body": "And this."},
        ])
    );
    let file = office.data("printer_get", json!({"id": 1})).await;
    assert_eq!(file["mail_ids"], json!([1]));
    // The floor tells the room about a new mail.
    let activities = office.floor.activities.lock().unwrap();
    let is_read = |activity: &Activity| matches!(activity, Activity::Machine { .. });
    assert!(activities.iter().all(is_read), "{activities:?}");
}

#[tokio::test]
async fn the_work_tools_check_their_arguments() {
    let office = Office::new().await;
    for (tool, arguments, expected) in [
        ("work_start", json!({}), "Missing todo_id."),
        ("work_start", json!({"todo_id": 0}), "todo_id"),
        ("work_get", json!({"todo_id": 1, "id": 1}), "\"id\""),
        ("work_submit", json!({"todo_id": 1}), "Missing summary."),
        (
            "work_submit",
            json!({"todo_id": 1, "summary": " "}),
            "summary",
        ),
        (
            "work_reply",
            json!({"todo_id": 1, "text": "x"}),
            "Missing comment_id.",
        ),
        (
            "work_comment",
            json!({"todo_id": 1, "file": "a", "line": 1, "side": "left", "text": "x"}),
            "Invalid side: use old for a removed line, or new.",
        ),
        (
            "work_comment",
            json!({"todo_id": 1, "file": "a", "line": 0, "side": "new", "text": "x"}),
            "line",
        ),
        ("work_send_back", json!({"todo_id": 1}), "Missing text."),
        ("work_approve", json!({"todo_id": 1}), "Missing authority."),
        (
            "work_approve",
            json!({"todo_id": 1, "authority": ""}),
            "authority",
        ),
    ] {
        let error = office.error(tool, arguments.clone()).await;
        assert!(error.contains(expected), "{tool} {arguments}: {error}");
    }
    assert!(office.floor.calls.lock().unwrap().is_empty());

    let started = office.data("work_start", json!({"todo_id": 1})).await;
    assert_eq!(
        started,
        json!({"todo_id": 1, "state": "in_progress", "path": "/copy", "branch": "todo-1",
            "target_branch": "main", "comments": []})
    );
    let comment = json!({"todo_id": 1, "file": "a b", "line": 7, "side": "old", "text": "Why?"});
    office.data("work_comment", comment).await;
    office
        .data("work_send_back", json!({"todo_id": 1, "text": ""}))
        .await;
    let job = json!({"description": "Build the project", "argv": ["make"], "todo_id": 1});
    office.data("background_start", job).await;
    let calls = office.floor.calls.lock().unwrap().clone();
    assert_eq!(
        calls[1..],
        [
            "work 1 Comment { file: \"a b\", side: Old, line: 7, text: \"Why?\" }",
            "work 1 SendBack { text: \"\" }",
            "job [\"make\"] 1800 to-do 1",
        ]
    );
    let activities = office.floor.activities.lock().unwrap();
    assert!(matches!(&activities[0], Activity::Todo { tool } if tool == "work_start"));
}

#[tokio::test]
async fn todo_metadata_is_validated_filtered_and_updated() {
    let office = Office::new().await;
    let reply = office.rpc("tools/list", json!({})).await;
    let tools = reply["result"]["tools"].as_array().unwrap();
    for (name, tag_field) in [
        (builtin::TODO_CREATE, "tags"),
        (builtin::TODO_UPDATE, "tags"),
        (builtin::TODO_LIST, "tag"),
    ] {
        let schema = &tools.iter().find(|tool| tool["name"] == name).unwrap()["inputSchema"];
        let tag = json!({"type": "string", "pattern": "^[a-z0-9_-]+$"});
        let tag = if tag_field == "tags" {
            json!({"type": "array", "items": tag})
        } else {
            tag
        };
        assert_eq!(schema["properties"][tag_field], tag);
        assert_eq!(
            schema["properties"]["priority"]["enum"],
            json!(["urgent", "high", "normal", "low"])
        );
    }
    for name in [builtin::TODO_CREATE, builtin::TODO_UPDATE] {
        let tool = tools.iter().find(|tool| tool["name"] == name).unwrap();
        let properties = &tool["inputSchema"]["properties"];
        assert_eq!(properties["file_ids"]["maxItems"], json!(8));
        assert!(properties["file_ids"]["minItems"].is_null());
        assert_eq!(properties["paths"]["type"], "array");
    }
    let root = office
        .data(
            "todo_create",
            json!({"title": "Root", "priority": "high", "tags": ["ops", "fast_2", "ops"]}),
        )
        .await;
    assert_eq!(root["priority"], "high");
    assert_eq!(root["tags"], json!(["ops", "fast_2"]));
    let child = office
        .data("todo_create", json!({"title": "Child", "parent_id": 1}))
        .await;
    assert_eq!(child["priority"], "normal");
    assert_eq!(child["tags"], json!([]));
    let detail = office.data("todo_get", json!({"id": 2})).await;
    assert_eq!(detail["ancestors"][0]["tags"], root["tags"]);
    let detail = office.data("todo_get", json!({"id": 1})).await;
    assert_eq!(detail["subtasks"][0]["priority"], child["priority"]);

    for (filters, count) in [
        (json!({"tag": "ops", "priority": "high", "root_id": 1}), 1),
        (json!({"tag": "ops", "priority": "normal"}), 0),
        (json!({"tag": "ops", "parent_id": 1}), 0),
    ] {
        let list = office.data("todo_list", filters).await;
        assert_eq!(list["tasks"].as_array().unwrap().len(), count);
    }
    let updated = office
        .data("todo_update", json!({"id": 1, "priority": "low"}))
        .await;
    assert_eq!(updated["tags"], root["tags"]);
    let cleared = office
        .data("todo_update", json!({"id": 1, "tags": []}))
        .await;
    assert_eq!(cleared["priority"], "low");
    assert_eq!(cleared["tags"], json!([]));

    for (tool, arguments, field) in [
        ("todo_create", json!({"title": "Bad", "tags": [""]}), "tag"),
        (
            "todo_create",
            json!({"title": "Bad", "priority": null}),
            "priority",
        ),
        ("todo_update", json!({"id": 1, "tags": null}), "tags"),
        ("todo_update", json!({"id": 1, "tags": [false]}), "tags"),
        ("todo_update", json!({"id": 1, "tags": ["Upper"]}), "tag"),
        ("todo_list", json!({"priority": "medium"}), "priority"),
        ("todo_list", json!({"tag": "with space"}), "tag"),
    ] {
        assert!(office.error(tool, arguments).await.contains(field));
    }
}

#[tokio::test]
async fn wrong_arguments_name_the_field() {
    let office = Office::new().await;
    for (tool, arguments, expected) in [
        ("send_message", json!({"agent_id": 2}), "Missing message."),
        ("send_message", json!({"message": "x"}), "Missing agent_id."),
        (
            "send_message",
            json!({"agent_id": 0, "message": "x"}),
            "agent_id",
        ),
        (
            "send_message",
            json!({"agent_id": 9, "message": "x"}),
            "Unknown agent",
        ),
        (
            "send_message",
            json!({"agent_id": 2, "message": "x", "to": 1}),
            "\"to\"",
        ),
        ("list_agents", json!({"all": true}), "\"all\""),
        (
            "edit_agent",
            json!({"agent_id": 2, "harness": "gemini"}),
            "Invalid harness: use one of claude, pi, agy, codex, copilot.",
        ),
        ("ask_user", json!({"questions": []}), "questions"),
        ("attach_files", json!({"paths": vec!["a"; 17]}), "16"),
        ("printer_get", json!({"id": 9}), "File not found"),
        ("printer_get", json!({}), "Missing id."),
        ("background_start", json!({"argv": ["make"]}), "description"),
        (
            "background_start",
            json!({"argv": ["make"], "description": "  "}),
            "description",
        ),
        (
            "background_start",
            json!({"description": "Build the project", "argv": ["make"], "timeout_seconds": 0}),
            "timeout_seconds",
        ),
        (
            "background_delete",
            json!({"job_id": 1}),
            "Stop the background job first.",
        ),
        ("todo_create", json!({"title": "x".repeat(257)}), "256"),
        (
            "todo_get",
            json!({"id": 5}),
            "To-do not found in this project.",
        ),
    ] {
        let error = office.error(tool, arguments.clone()).await;
        assert!(error.contains(expected), "{tool} {arguments}: {error}");
    }
    let params = json!({"name": "list_agents", "arguments": []});
    let answer = office.rpc("tools/call", params).await;
    assert_eq!(answer["result"]["isError"], true);
    assert!(office.floor.calls.lock().unwrap().is_empty());
    assert!(office.floor.activities.lock().unwrap().is_empty());
}

#[tokio::test]
async fn an_agent_with_a_question_can_only_read() {
    let office = Office::new().await;
    office.open_machine().await;
    *office.floor.waiting.lock().unwrap() = true;
    for tool in ["list_agents", "todo_list", "background_list", "tests__echo"] {
        let result = office.call(tool, json!({})).await;
        assert!(result["isError"].is_null(), "{tool}: {result}");
    }
    let message = json!({"agent_id": 2, "message": "Hi"});
    assert_eq!(office.error("send_message", message).await, "Waiting");
    assert_eq!(
        office.error("todo_create", json!({"title": "x"})).await,
        "Waiting"
    );
    assert_eq!(office.error("tests__secret", json!({})).await, "Waiting");
}

#[tokio::test]
async fn a_large_result_is_a_tool_error() {
    let office = Office::new().await;
    // The text is in the result two times.
    *office.floor.output.lock().unwrap() = "x".repeat(7 << 20);
    office.data("background_output", json!({"job_id": 1})).await;
    *office.floor.output.lock().unwrap() = "x".repeat(9 << 20);
    let error = office
        .error("background_output", json!({"job_id": 1}))
        .await;
    assert!(error.starts_with("The result of background_output has 188"));
    assert!(error.ends_with(" bytes. The limit is 16 MiB. Ask for less data."));
    let jobs = office.data("background_list", json!({})).await;
    assert_eq!(jobs["jobs"][0]["command"], "make \"all tests\"");
}

#[tokio::test]
async fn a_long_message_arrives_complete() {
    let office = Office::new().await;
    let text = "long ".repeat(400_000);
    office
        .data("send_message", json!({"agent_id": 2, "message": text}))
        .await;
    assert!(office.floor.calls.lock().unwrap()[0].len() > text.len());
}

#[tokio::test]
async fn external_machines_are_in_the_list_and_a_client_hears_of_changes() {
    let office = Office::new().await;
    let request = format!(
        "GET /mcp HTTP/1.1\r\nHost: {}\r\nAuthorization: {TOKEN}\r\nAccept: text/event-stream\r\n\r\n",
        office.address()
    );
    let mut events = office.connect(request.as_bytes()).await;
    let mut seen = String::new();
    let mut until = async |text: &str| {
        let mut part = [0; 1024];
        while !seen.contains(text) {
            let count = within(events.read(&mut part)).await.unwrap();
            assert!(count > 0, "closed: {seen}");
            seen.push_str(std::str::from_utf8(&part[..count]).unwrap());
        }
    };
    until("Content-Type: text/event-stream").await;
    office.open_machine().await;
    until("notifications/tools/list_changed").await;

    let answer = office.rpc("tools/list", json!({})).await;
    let names: Vec<&str> = answer["result"]["tools"]
        .as_array()
        .unwrap()
        .iter()
        .map(|tool| tool["name"].as_str().unwrap())
        .collect();
    assert_eq!(names[35..37], ["ask_user", "tests__echo"]);
    assert_eq!(names.iter().collect::<HashSet<_>>().len(), names.len());
    let result = office.call("tests__echo", json!({"a": 1})).await;
    assert_eq!(result["structuredContent"], json!({"a": 1}));
    assert_eq!(office.error("tests__fail", json!({})).await, "It failed.");
    assert!(
        office
            .floor
            .activities
            .lock()
            .unwrap()
            .iter()
            .any(|activity| matches!(activity, Activity::Machine { .. }))
    );

    // The end of the session closes the stream.
    *office.floor.revoked.lock().unwrap() = true;
    let mut rest = Vec::new();
    within(events.read_to_end(&mut rest)).await.unwrap();
    office.machines.close().await;
}

#[tokio::test]
async fn slow_calls_run_side_by_side() {
    let office = Office::new().await;
    office.open_machine().await;
    let calls = (0..12).map(|_| office.call("tests__wait", json!({})));
    let mut waiting = Vec::from_iter(calls.map(Box::pin));
    let ping = office.rpc("ping", json!({}));
    assert_eq!(within(ping).await["result"], json!({}));
    for call in &mut waiting {
        assert_eq!(within(call).await["content"][0]["text"], "done");
    }
    office.machines.close().await;
}
