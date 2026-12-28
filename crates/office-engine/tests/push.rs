//! The shared bridge routes authenticated pushes to the live floor.

mod common;

use std::fs;
use std::io::{Read, Write};
use std::net::TcpStream;

use office_core::ids::{FileId, TicketId, TodoId};
use office_core::printer::FileOwner;
use serde_json::{Value, json};

use common::{LIMIT, World, until};

fn frame(stream: &mut TcpStream, value: &Value) {
    let data = value.to_string();
    stream
        .write_all(&(data.len() as u32).to_le_bytes())
        .unwrap();
    stream.write_all(data.as_bytes()).unwrap();
}

fn receive(stream: &mut TcpStream) -> Value {
    let mut size = [0; 4];
    stream.read_exact(&mut size).unwrap();
    let mut payload = vec![0; u32::from_le_bytes(size) as usize];
    stream.read_exact(&mut payload).unwrap();
    serde_json::from_slice(&payload).unwrap()
}

fn connect(world: &World) -> TcpStream {
    let path = world.folders().app().join("bridge.json");
    let address = until("the bridge published its address", || {
        let data = fs::read(&path).ok()?;
        serde_json::from_slice::<Value>(&data).ok()
    });
    let port = u16::try_from(address["port"].as_u64().unwrap()).unwrap();
    let mut stream = TcpStream::connect(("127.0.0.1", port)).unwrap();
    stream.set_read_timeout(Some(LIMIT)).unwrap();
    frame(
        &mut stream,
        &json!({"type": "hello", "token": address["token"]}),
    );
    stream
}

#[test]
fn external_tools_can_push_to_an_open_floor() {
    let world = World::new();
    let floor = world.open();
    let mut stream = connect(&world);
    let nonce = "00000000-0000-0000-0000-000000000001";
    let path = &floor.view().path;
    let mut todo = json!({
        "type": "todo.create", "nonce": nonce, "path": path, "title": "External task",
        "description": "More information", "priority": "high", "tags": ["backlog"],
    });
    let mut file = json!({
        "type": "printer.add", "nonce": nonce, "path": path, "name": "note.txt",
        "data": "aGVsbG8=", "source": "Example", "keep": true,
    });
    let mut ticket = json!({
        "type": "ticket.create", "nonce": nonce, "path": path, "title": "External ticket",
        "body": "See attachment.", "source": "Example", "url": "https://example.test/",
        "fields": [["Repository", "sample/project"], ["Reference", "issue-1"]],
        "files": ["note.txt"],
    });
    let attachment =
        json!({"type": "ticket.file", "nonce": nonce, "name": "note.txt", "data": "aGk="});
    for _ in 0..2 {
        frame(&mut stream, &todo);
        let result = receive(&mut stream);
        assert_eq!(result["status"], "created", "{result}");
        assert_eq!(result["todo"], 1);
        frame(&mut stream, &file);
        let result = receive(&mut stream);
        assert_eq!(result["status"], "created", "{result}");
        assert_eq!(result["file"], 1);
        frame(&mut stream, &ticket);
        frame(&mut stream, &attachment);
        let result = receive(&mut stream);
        assert_eq!(result["status"], "created", "{result}");
        assert_eq!(result["ticket"], 1);
        stream = connect(&world);
    }
    let view = floor.view();
    let task = view.todos.get(TodoId::FIRST).unwrap();
    assert_eq!(task.record.title, "External task");
    assert_eq!(task.record.tags, ["backlog"]);
    assert_eq!(view.todos.iter().count(), 1);
    let file_view = view.printer.get(FileId::FIRST).unwrap();
    assert_eq!(file_view.file.owner, FileOwner::Source("Example".into()));
    assert!(file_view.file.kept);
    assert_eq!(fs::read(&file_view.path).unwrap(), b"hello");
    let saved_ticket = view.tickets.get(TicketId::FIRST).unwrap();
    let source = &saved_ticket.ticket.source;
    assert_eq!(source.source, "Example");
    assert_eq!(
        source.fields,
        [
            ("Repository".into(), "sample/project".into()),
            ("Reference".into(), "issue-1".into()),
        ]
    );
    assert_eq!(saved_ticket.attachments.len(), 1);
    assert_eq!(fs::read(&saved_ticket.attachments[0].path).unwrap(), b"hi");

    ticket["source"] = json!("Another source");
    frame(&mut stream, &ticket);
    frame(&mut stream, &attachment);
    assert_eq!(receive(&mut stream)["ticket"], 2);

    todo["path"] = json!(world.path("closed"));
    frame(&mut stream, &todo);
    assert_eq!(receive(&mut stream)["status"], "closed");
    todo["nonce"] = json!("BAD");
    frame(&mut stream, &todo);
    assert_eq!(receive(&mut stream)["status"], "failed");
    file["data"] = json!("not-base64?");
    frame(&mut stream, &file);
    assert_eq!(receive(&mut stream)["status"], "failed");
}

#[cfg(unix)]
#[test]
fn an_external_todo_runs_a_hook_after_the_floor_is_saved() {
    use office_core::state::StateFolder;

    let world = World::new();
    let floor = world.open();
    let state = StateFolder::open(floor.state_folder()).unwrap().unwrap();
    state.replace("hooks.json", b"{bad").unwrap();
    let mut stream = connect(&world);
    let mut todo = json!({
        "type": "todo.create", "nonce": "00000000-0000-0000-0000-000000000001",
        "path": floor.view().path, "title": "External task",
    });
    frame(&mut stream, &todo);
    assert_eq!(receive(&mut stream)["status"], "created");
    until("the hook logs malformed JSON", || {
        let data = state.read("hooks.log").ok()??;
        String::from_utf8_lossy(&data)
            .contains("hooks.json")
            .then_some(())
    });

    frame(
        &mut stream,
        &json!({
            "type": "printer.add", "nonce": "00000000-0000-0000-0000-000000000001",
            "path": floor.view().path, "name": "note.txt", "data": "aGVsbG8=", "source": "Example",
        }),
    );
    let file = receive(&mut stream);
    assert_eq!(file["status"], "created", "{file}");
    todo["file_ids"] = json!([file["file"]]);

    let program = r#"read -r data || test -n "$data" || exit 1
        test "$CLANKER_OFFICE_EVENT" = todo.created || exit 2
        test "$CLANKER_OFFICE_ORIGIN" = external || exit 3
        test "$PWD" = "$CLANKER_OFFICE_PROJECT" || exit 4
        grep -q 'Second task' "$CLANKER_OFFICE_STATE_DIR/todos.json" || exit 5
        printf '%s' "$data" > "$CLANKER_OFFICE_STATE_DIR/received.part"
        mv "$CLANKER_OFFICE_STATE_DIR/received.part" "$CLANKER_OFFICE_STATE_DIR/received.json"
    "#;
    let config = json!({"whiteboard": {"on": {"todo.created": [["/bin/sh", "-c", program]]}}});
    state
        .replace("hooks.json", config.to_string().as_bytes())
        .unwrap();
    todo["nonce"] = json!("00000000-0000-0000-0000-000000000002");
    todo["title"] = json!("Second task");
    frame(&mut stream, &todo);
    assert_eq!(receive(&mut stream)["status"], "created");
    let received = until("the hook receives the durable event", || {
        let data = fs::read(state.file("received.json")).ok()?;
        serde_json::from_slice::<Value>(&data).ok()
    });
    assert_eq!(received["origin"], "external");
    assert_eq!(received["todo"]["title"], "Second task");
    assert_eq!(received["todo"]["id"], 2);
    assert_eq!(received["todo"]["files"], todo["file_ids"]);
    assert_eq!(received["project"], todo["path"]);
}

#[test]
fn the_bridge_lists_changes_and_deletes_todos_and_sends_mail() {
    use office_core::harness::Harness;

    let world = World::new();
    let floor = world.open();
    let ada = floor.hire("Ada", Harness::Claude, None);
    let hold = common::Hold::new(&world);
    let mut stream = connect(&world);
    let path = &floor.view().path;
    let mut request = |message: Value| {
        let mut message = message;
        message["path"] = json!(path);
        frame(&mut stream, &message);
        receive(&mut stream)
    };
    let attachment = request(json!({
        "type": "printer.add", "nonce": "00000000-0000-0000-0000-000000000001",
        "name": "note.txt", "data": "aGVsbG8=", "source": "Example",
    }));
    assert_eq!(attachment["status"], "created", "{attachment}");
    let other = request(json!({
        "type": "printer.add", "nonce": "00000000-0000-0000-0000-000000000002",
        "name": "note.txt", "data": "aGk=", "source": "Example",
    }));
    assert_eq!(other["status"], "created", "{other}");
    fs::write(world.project().join("details.txt"), "details").unwrap();
    fs::write(world.project().join("replacement.txt"), "replacement").unwrap();
    let todo = request(json!({
        "type": "todo.create", "nonce": "00000000-0000-0000-0000-000000000001",
        "title": "Draft", "tags": ["backlog"],
        "file_ids": [attachment["file"], other["file"]], "paths": ["details.txt"],
    }));
    assert_eq!(todo["status"], "created", "{todo}");
    let update = request(
        json!({"type": "todo.update", "id": todo["todo"], "title": "Review", "priority": "high"}),
    );
    assert_eq!(update["status"], "ok", "{update}");
    let list = request(json!({"type": "todo.list", "priority": "high"}));
    assert_eq!(list["tasks"][0]["title"], "Review", "{list}");
    assert_eq!(list["tasks"][0]["files"][0]["file_id"], attachment["file"]);
    assert_eq!(list["tasks"][0]["files"][0]["name"], "note.txt");
    assert_eq!(list["tasks"][0]["files"][1]["name"], "note-2.txt");
    assert_eq!(list["tasks"][0]["files"][2]["name"], "details.txt");
    let keep = request(json!({
        "type": "todo.update", "id": todo["todo"],
        "file_ids": [other["file"]], "paths": ["replacement.txt"]
    }));
    assert_eq!(keep["status"], "ok", "{keep}");
    let kept = request(json!({"type": "todo.list"}));
    assert_eq!(kept["tasks"][0]["files"][0]["file_id"], other["file"]);
    assert_eq!(kept["tasks"][0]["files"][0]["name"], "note-2.txt");
    assert_eq!(kept["tasks"][0]["files"][1]["name"], "replacement.txt");
    let bad = request(json!({
        "type": "todo.update", "id": todo["todo"], "title": "Ignored", "paths": ["missing.txt"]
    }));
    assert_eq!(bad["status"], "failed", "{bad}");
    assert_eq!(
        request(json!({"type": "todo.list"}))["tasks"],
        kept["tasks"]
    );
    let clear = request(json!({"type": "todo.update", "id": todo["todo"], "file_ids": []}));
    assert_eq!(clear["status"], "ok", "{clear}");
    assert_eq!(
        request(json!({"type": "todo.list"}))["tasks"][0]["files"],
        json!([])
    );
    let deleted = request(json!({"type": "todo.delete", "id": todo["todo"]}));
    assert_eq!(deleted["status"], "ok", "{deleted}");
    assert_eq!(request(json!({"type": "todo.list"}))["tasks"], json!([]));

    let mut addressed = json!({"type": "mail.send", "to": "Ada", "from": "CI", "subject": "Review", "body": "Please review."});
    let sent = request(addressed.clone());
    assert_eq!(sent["status"], "created", "{sent}");
    common::until("the labeled message reaches Ada", || {
        common::inputs(&world, Harness::Claude)
            .iter()
            .any(|text| text.contains("CI sent mail #1"))
            .then_some(())
    });
    let reply = request(
        json!({"type": "mail.reply", "id": sent["mail"], "body": "More context.", "from": "GitHub"}),
    );
    assert_eq!(reply["status"], "ok", "{reply}");
    let opened = floor.view();
    let mail = &opened.mails.mails[0].mail;
    use office_core::mail::MailAuthor;
    assert_eq!(mail.messages[0].author, MailAuthor::External("CI".into()));
    assert_eq!(
        mail.messages[1].author,
        MailAuthor::External("GitHub".into())
    );

    addressed["to"] = json!(ada);
    addressed["from"] = json!("x".repeat(65));
    assert_eq!(request(addressed.clone())["status"], "failed");
    addressed.as_object_mut().unwrap().remove("from");
    let sent = request(addressed);
    assert_eq!(sent["status"], "created", "{sent}");
    let reply = request(json!({"type": "mail.reply", "id": sent["mail"], "body": "More context."}));
    assert_eq!(reply["status"], "ok", "{reply}");
    let list = request(json!({"type": "mail.list"}));
    assert_eq!(list["mails"].as_array().unwrap().len(), 2);
    assert_eq!(list["mails"][0]["agent_id"], json!(ada));
    assert_eq!(floor.view().mails.mails[0].mail.messages.len(), 2);
    drop(hold);
}
