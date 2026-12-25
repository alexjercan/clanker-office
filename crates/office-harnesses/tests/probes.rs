//! The account probes against fake tools.

mod common;

use std::fs;
use std::time::Duration;

use common::{Fakes, assert_ended, until};
use office_core::account::{Account, AccountState, MONTHLY_ALLOWANCE, Quota};
use office_core::harness::Harness;
use office_harnesses::probe::Probe;

const FIVE_HOURS: u64 = 18_000;
const WEEK: u64 = 604_800;
/// The fakes that do not answer must not make the tests slow.
const SHORT: Duration = Duration::from_millis(1200);

fn fakes(mode: &str) -> Fakes {
    let mut fakes = Fakes::empty();
    for harness in Harness::ALL {
        fakes.install(harness.id(), include_str!("fixtures/fake_account.py"));
    }
    fakes.environment.set("FAKE_MODE", mode);
    fakes
}

fn probe(fakes: &Fakes, harness: Harness, models: &[&str]) -> Probe {
    Probe {
        environment: fakes.environment.clone(),
        time: SHORT,
        ..Probe::new(
            harness,
            models.iter().map(|model| (*model).to_owned()).collect(),
            fakes.project(),
        )
    }
}

async fn run(fakes: &Fakes, harness: Harness) -> Account {
    probe(fakes, harness, &["local/model"]).run(|| {}).await
}

fn quota(percent_used: f64, period: u64, reset_at: Option<i64>) -> Quota {
    Quota {
        percent_used,
        period_seconds: Some(period),
        reset_at,
        label: None,
    }
}

fn connected(quotas: Vec<Quota>) -> Account {
    Account {
        state: AccountState::Connected,
        quotas,
    }
}

fn lines(fakes: &Fakes, name: &str) -> Vec<String> {
    let text = fs::read_to_string(fakes.state().join(name)).unwrap_or_default();
    text.lines().map(str::to_owned).collect()
}

#[tokio::test]
async fn a_signed_in_account_has_its_quotas() {
    let fakes = fakes("yes");
    let codex = vec![
        quota(25.0, FIVE_HOURS, Some(1_730_947_200)),
        quota(52.5, WEEK, Some(4_000_000_000)),
    ];
    let claude = vec![
        quota(23.0, FIVE_HOURS, Some(1_797_440_400)),
        quota(62.5, WEEK, Some(1_835_481_600)),
    ];
    let agy = vec![
        quota(25.0, FIVE_HOURS, None),
        quota(87.5, WEEK, Some(1_835_481_600)),
    ];
    let mut month = quota(27.5, 31 * 24 * 3600, Some(4_070_908_800));
    month.label = Some(MONTHLY_ALLOWANCE);
    for (harness, quotas, early) in [
        (Harness::Codex, codex, 1),
        (Harness::Claude, claude, 1),
        (Harness::Agy, agy, 0),
        (Harness::Copilot, vec![month], 1),
        (Harness::Pi, Vec::new(), 0),
    ] {
        let mut calls = 0;
        let account = probe(&fakes, harness, &["local/model"])
            .run(|| calls += 1)
            .await;
        assert_eq!(account, connected(quotas), "{harness:?}");
        assert_eq!(calls, early, "{harness:?}");
    }
    assert_eq!(
        lines(&fakes, "codex.methods"),
        [
            "initialize",
            "initialized",
            "account/read",
            "account/rateLimits/read"
        ]
    );
    assert_eq!(
        lines(&fakes, "copilot.methods"),
        ["auth.getStatus", "account.getQuota"]
    );
}

#[tokio::test]
async fn a_signed_out_account_gets_no_more_requests() {
    let fakes = fakes("out");
    for harness in Harness::ALL {
        assert_eq!(
            run(&fakes, harness).await,
            Account::new(AccountState::SignedOut),
            "{harness:?}"
        );
    }
    assert_eq!(
        lines(&fakes, "codex.methods"),
        ["initialize", "initialized", "account/read"]
    );
    assert_eq!(lines(&fakes, "copilot.methods"), ["auth.getStatus"]);
    assert!(lines(&fakes, "claude.usage").is_empty());
}

#[tokio::test]
async fn a_wrong_answer_is_not_a_signed_out_account() {
    let bad = fakes("bad");
    let missing = Fakes::empty();
    for harness in Harness::ALL {
        for fakes in [&bad, &missing] {
            assert_eq!(
                run(fakes, harness).await,
                Account::new(AccountState::Unavailable),
                "{harness:?}"
            );
        }
    }
    let none = probe(&bad, Harness::Pi, &[]).run(|| {}).await;
    assert_eq!(none.state, AccountState::Unavailable, "Pi without models");
    assert_eq!(
        run(&fakes("drop_input"), Harness::Codex).await.state,
        AccountState::Unavailable
    );
    let fakes = fakes("auth_hang");
    assert_eq!(
        run(&fakes, Harness::Claude).await.state,
        AccountState::Unavailable
    );
    assert!(lines(&fakes, "claude.usage").is_empty());
}

#[tokio::test]
async fn pi_needs_one_ready_model() {
    let fakes = fakes("custom");
    let account = probe(&fakes, Harness::Pi, &["example/missing", "example/ready"])
        .run(|| {})
        .await;
    assert_eq!(account.state, AccountState::Connected);
    assert_eq!(
        lines(&fakes, "pi.models"),
        ["example/missing", "example/ready"]
    );
}

#[tokio::test]
async fn a_missing_quota_keeps_the_account() {
    let partial = fakes("partial");
    let first = quota(25.0, FIVE_HOURS, Some(1_730_947_200));
    assert_eq!(run(&partial, Harness::Codex).await, connected(vec![first]));
    let weekly = quota(87.5, WEEK, Some(1_835_481_600));
    assert_eq!(run(&partial, Harness::Agy).await, connected(vec![weekly]));
    // The reset is not in UTC. It is two hours earlier.
    let session = quota(23.0, FIVE_HOURS, Some(1_797_440_400));
    let shifted = quota(62.5, WEEK, Some(1_835_481_600 - 7200));
    assert_eq!(
        run(&partial, Harness::Claude).await,
        connected(vec![session, shifted])
    );

    for (mode, harnesses) in [
        (
            "quota_error",
            &[Harness::Codex, Harness::Claude, Harness::Copilot][..],
        ),
        (
            "quota_hang",
            &[Harness::Codex, Harness::Claude, Harness::Copilot],
        ),
        ("no_limits", &[Harness::Claude]),
        ("oversize", &[Harness::Codex]),
        ("unlimited", &[Harness::Copilot]),
        ("invalid_quota", &[Harness::Copilot]),
    ] {
        let fakes = fakes(mode);
        for harness in harnesses {
            assert_eq!(
                run(&fakes, *harness).await,
                connected(Vec::new()),
                "{harness:?} {mode}"
            );
        }
    }
}

#[tokio::test]
async fn copilot_has_a_monthly_allowance() {
    // This reset is not at the start of a month, so it is not the reset of the allowance.
    let used = Quota {
        percent_used: 100.0,
        period_seconds: None,
        reset_at: None,
        label: Some(MONTHLY_ALLOWANCE),
    };
    assert_eq!(
        run(&fakes("exhausted"), Harness::Copilot).await,
        connected(vec![used])
    );
    // Some messages come in one write, and then the tool ends.
    assert_eq!(
        run(&fakes("buffered_eof"), Harness::Copilot)
            .await
            .quotas
            .len(),
        1
    );
}

#[tokio::test]
async fn a_probe_leaves_no_process() {
    let fakes = fakes("hang");
    for harness in [Harness::Codex, Harness::Claude, Harness::Agy] {
        assert_eq!(run(&fakes, harness).await.state, AccountState::Unavailable);
        let file = fakes.state().join(format!("{}.pids", harness.id()));
        assert_ended(&fs::read_to_string(&file).unwrap()).await;

        // A dropped probe also ends its processes.
        fs::remove_file(&file).unwrap();
        let mut probe = probe(&fakes, harness, &[]);
        probe.time = common::LIMIT;
        let task = tokio::spawn(async move { probe.run(|| {}).await });
        until(|| file.exists()).await;
        task.abort();
        assert_ended(&fs::read_to_string(&file).unwrap()).await;
    }
}
