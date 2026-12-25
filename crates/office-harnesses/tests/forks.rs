//! One question to a copy of a session.

mod common;

use std::future::pending;
use std::time::Duration;

use common::{Fakes, session_id};
use office_core::harness::Harness;
use office_core::session::SessionId;
use office_harnesses::fork::{ANSWER_LIMIT, ANSWER_TIME, Answer, ForkError, Question, ask};
use office_harnesses::protocol::{Action, OpenSession};

async fn source(fakes: &Fakes, harness: Harness) -> SessionId {
    let open = OpenSession::new(harness).unwrap();
    let mut chat = fakes.start(harness, open.clone()).unwrap();
    let actions = chat.until(|action| *action == Action::Ready).await;
    chat.turn("remember this").await;
    chat.session.stop().await.unwrap();
    match open {
        OpenSession::New { id: Some(id) } => id,
        _ => session_id(&actions).unwrap(),
    }
}

fn question(fakes: &Fakes, harness: Harness, source: &SessionId, text: &str) -> Question {
    let source = harness.can_fork().then(|| source.clone());
    let open = OpenSession::Fork {
        source,
        copy: SessionId::random().unwrap(),
    };
    Question {
        session: fakes.options(harness, open),
        text: text.to_owned(),
        time: ANSWER_TIME,
    }
}

fn copies(fakes: &Fakes) -> usize {
    let files = std::fs::read_dir(fakes.state()).unwrap();
    files
        .filter(|file| {
            file.as_ref()
                .unwrap()
                .path()
                .extension()
                .is_some_and(|kind| kind == "jsonl")
        })
        .count()
}

#[tokio::test]
async fn a_copy_answers_and_the_source_does_not_change() {
    let fakes = Fakes::all();
    for harness in Harness::ALL {
        let id = source(&fakes, harness).await;
        let saved =
            || std::fs::read(fakes.state().join(format!("{}-{id}.session", harness.id()))).unwrap();
        let before = saved();
        let Answer { result, warning } =
            ask(question(&fakes, harness, &id, "recall"), pending()).await;
        // Copilot cannot copy a session, so it starts an empty one.
        let first = if harness == Harness::Copilot {
            "First: recall"
        } else {
            "First: remember this"
        };
        assert_eq!(
            (result.as_deref(), warning),
            (Ok(first), None),
            "{harness:?}"
        );
        assert_eq!(saved(), before, "{harness:?}");
        assert_eq!(copies(&fakes), 0, "{harness:?}");

        // A copy gets no credential of the office.
        for kind in ["argv", "env"] {
            let given = fakes.records(harness, kind).pop().unwrap().to_string();
            assert!(!given.contains("Bearer"), "{harness:?}");
        }
        let given = fakes.records(harness, "input");
        let opened = given
            .iter()
            .rev()
            .find(|frame| frame["params"]["cwd"].is_string());
        assert!(
            !opened.is_some_and(|frame| frame.to_string().contains("Bearer")),
            "{harness:?}"
        );
        let long = ask(question(&fakes, harness, &id, "long"), pending())
            .await
            .result
            .unwrap();
        assert_eq!(
            long,
            format!("{}\n[Truncated]", "a".repeat(ANSWER_LIMIT)),
            "{harness:?}"
        );
    }
}

async fn failures(harness: Harness) {
    let fakes = Fakes::all();
    let id = source(&fakes, harness).await;
    let answer = ask(question(&fakes, harness, &id, "fail"), pending()).await;
    assert_eq!(
        answer.result.unwrap_err().to_string(),
        "Test provider error",
        "{harness:?}"
    );
    let answer = ask(question(&fakes, harness, &id, "exit"), pending()).await;
    assert_eq!(
        answer.result.unwrap_err().to_string(),
        "CLI exited; check the terminal",
        "{harness:?}"
    );

    let mut slow = question(&fakes, harness, &id, "wait");
    slow.time = Duration::from_millis(400);
    assert_eq!(
        ask(slow, pending()).await.result,
        Err(ForkError::Timeout),
        "{harness:?}"
    );
    let cancel = tokio::time::sleep(Duration::from_millis(400));
    let answer = ask(question(&fakes, harness, &id, "wait"), cancel).await;
    assert_eq!(
        answer,
        Answer {
            result: Err(ForkError::Cancelled),
            warning: None
        },
        "{harness:?}"
    );
    assert_eq!(copies(&fakes), 0, "{harness:?}");
}

#[tokio::test]
async fn a_copy_can_fail() {
    let mut tasks = tokio::task::JoinSet::new();
    for harness in Harness::ALL {
        tasks.spawn(failures(harness));
    }
    tasks.join_all().await;
}

#[tokio::test]
async fn agy_must_support_a_copy() {
    let fakes = Fakes::with_mode("no-fork");
    let id = source(&fakes, Harness::Agy).await;
    let answer = ask(question(&fakes, Harness::Agy, &id, "recall"), pending()).await;
    let error = answer.result.unwrap_err().to_string();
    assert_eq!(error, "AGY did not advertise support for forking sessions");
}
