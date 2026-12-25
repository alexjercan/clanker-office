//! Ask a harness for its account and its quotas. A probe uses no tokens and starts no session.

use std::path::{Path, PathBuf};
use std::time::Duration;

use jiff::civil::Time;
use jiff::tz::TimeZone;
use jiff::{Timestamp, ToSpan};
use office_core::account::{Account, AccountState, MONTHLY_ALLOWANCE, Quota};
use office_core::harness::Harness;
use office_core::time;
use serde_json::{Value, json};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::process::{ChildStdin, ChildStdout};

use crate::environment::Environment;
use crate::json as read;
use crate::launch::{self, Launch};
use crate::process::{ErrorOutput, Process};
use crate::protocol::MCP_NAME;

/// The time for one probe.
pub const PROBE_TIME: Duration = Duration::from_secs(10);
/// A longer message is not a valid answer.
const MESSAGE_LIMIT: usize = 64 * 1024;
const READ_SIZE: usize = 16 * 1024;
const MINUTE: u64 = 60;
const FIVE_HOURS: u64 = 5 * 60 * MINUTE;
const WEEK: u64 = 7 * 24 * 60 * MINUTE;
const RESULT: &str = "result";
const METHOD: &str = "method";
const PARAMS: &str = "params";
const ID: &str = "id";
const STATUS: &str = "status";

#[derive(Clone, Debug)]
pub struct Probe {
    pub harness: Harness,
    /// Pi checks the sign-in for these models. One ready model is enough. The other harnesses ignore them.
    pub models: Vec<String>,
    pub folder: PathBuf,
    pub environment: Environment,
    pub time: Duration,
}

impl Probe {
    pub fn new(harness: Harness, models: Vec<String>, folder: PathBuf) -> Self {
        Self {
            harness,
            models,
            folder,
            environment: Environment::inherit(),
            time: PROBE_TIME,
        }
    }

    /// Run the probe. `signed_in` gets a call when the account is known but its quotas are not.
    /// A missing quota is not an error of the account.
    pub async fn run(&self, mut signed_in: impl FnMut()) -> Account {
        if self.harness == Harness::Pi {
            return Account::new(self.pi_models().await);
        }
        let mut account = Account::new(AccountState::Checking);
        let work = async {
            match self.harness {
                Harness::Codex => self.codex(&mut account, &mut signed_in).await,
                Harness::Claude => self.claude(&mut account, &mut signed_in).await,
                Harness::Agy => self.agy(&mut account).await,
                Harness::Copilot => self.copilot(&mut account, &mut signed_in).await,
                Harness::Pi => None,
            }
        };
        // The state says how far the probe came. A dropped probe kills its process group.
        let _ = tokio::time::timeout(self.time, work).await;
        if account.state == AccountState::Checking {
            account.state = AccountState::Unavailable;
        }
        account
    }

    /// Run a command to its end.
    async fn document(&self, arguments: &[&str]) -> Option<Document> {
        let launch =
            launch::tool(self.harness, arguments.iter().copied(), &self.environment).ok()?;
        let mut process = Process::start(&launch, &self.folder, ErrorOutput::Capture).ok()?;
        drop(process.take_input());
        let (output, errors) = (process.take_output()?, process.take_errors()?);
        let (output, errors) = tokio::join!(read_all(output), read_all(errors));
        Some(Document {
            output: output?,
            errors: errors?,
            code: process.finish().await?,
        })
    }

    async fn codex(&self, account: &mut Account, signed_in: &mut impl FnMut()) -> Option<()> {
        const INITIALIZE: u64 = 1;
        const ACCOUNT: u64 = 2;
        const LIMITS: u64 = 3;
        let mut stream =
            Stream::start(&launch::codex_server(&self.environment).ok()?, &self.folder)?;
        let client = json!({"name": MCP_NAME, "version": "1.0.0"});
        stream
            .send(&json!({METHOD: "initialize", ID: INITIALIZE, PARAMS: {"clientInfo": client}}))
            .await?;
        stream.codex_result(INITIALIZE).await?;
        stream
            .send(&json!({METHOD: "initialized", PARAMS: {}}))
            .await?;
        stream
            .send(&json!({METHOD: "account/read", ID: ACCOUNT, PARAMS: {"refreshToken": false}}))
            .await?;
        let result = stream.codex_result(ACCOUNT).await?;
        // A missing account is not the same as no account.
        let identity = result.get("account")?;
        if identity.is_null() {
            account.state = AccountState::SignedOut;
            return Some(());
        }
        read::text(identity, "type")?;
        account.state = AccountState::Connected;
        signed_in();
        stream
            .send(&json!({METHOD: "account/rateLimits/read", ID: LIMITS}))
            .await?;
        let result = stream.codex_result(LIMITS).await?;
        let limits = result.get("rateLimits")?;
        account.quotas = ["primary", "secondary"]
            .iter()
            .filter_map(|key| codex_quota(limits.get(key)?))
            .collect();
        Some(())
    }

    async fn claude(&self, account: &mut Account, signed_in: &mut impl FnMut()) -> Option<()> {
        const SIGNED_OUT_CODE: i32 = 1;
        const USAGE_ID: &str = "clanker-usage";
        let document = self.document(&["auth", "status", "--json"]).await?;
        account.state = match (document.json()?.get("loggedIn")?.as_bool()?, document.code) {
            (true, 0) => AccountState::Connected,
            (false, SIGNED_OUT_CODE) => AccountState::SignedOut,
            _ => return None,
        };
        if account.state == AccountState::SignedOut {
            return Some(());
        }
        signed_in();
        // Safe mode keeps the hooks, plugins and MCP servers of the user from a start.
        let arguments = [
            "--print",
            "--input-format",
            "stream-json",
            "--output-format",
            "stream-json",
            "--verbose",
            "--safe-mode",
            "--no-session-persistence",
        ];
        let launch = launch::tool(Harness::Claude, arguments, &self.environment).ok()?;
        let mut stream = Stream::start(&launch, &self.folder)?;
        let request = json!({"subtype": "get_usage"});
        stream
            .send(&json!({"type": "control_request", "request_id": USAGE_ID, "request": request}))
            .await?;
        loop {
            let message = stream.message().await?;
            let Some(response) = message.get("response") else {
                continue;
            };
            if read::text(&message, "type") != Some("control_response")
                || read::text(response, "request_id") != Some(USAGE_ID)
            {
                continue;
            }
            if read::text(response, "subtype") == Some("success") {
                let limits = response.get("response")?.get("rate_limits")?;
                account.quotas = [("five_hour", FIVE_HOURS), ("seven_day", WEEK)]
                    .iter()
                    .filter_map(|(key, period)| claude_quota(limits.get(key)?, *period))
                    .collect();
            }
            return Some(());
        }
    }

    async fn agy(&self, account: &mut Account) -> Option<()> {
        const USAGE: &str = "usage";
        const SIGN_IN: &str = "Error: Please sign in to view account usage. Launch the CLI without arguments to sign in.";
        let document = self.document(&[USAGE, "--json"]).await?;
        if document.code != 0 {
            let text = [document.output, document.errors].concat();
            if text.trim_ascii_end() == SIGN_IN.as_bytes() {
                account.state = AccountState::SignedOut;
            }
            return Some(());
        }
        let result = document.json()?;
        let command = result.get("command")?;
        if read::text(&result, STATUS) != Some("SUCCESS")
            || read::text(command, "name") != Some(USAGE)
        {
            return None;
        }
        let groups = command.get("data")?.get("groups")?.as_array()?;
        account.state = AccountState::Connected;
        // The agents use the Gemini models of AGY, not its models of other companies.
        account.quotas = [("gemini-5h", FIVE_HOURS), ("gemini-weekly", WEEK)]
            .iter()
            .filter_map(|(id, period)| {
                let mut buckets = groups
                    .iter()
                    .flat_map(|group| read::items(group, "buckets"));
                agy_quota(
                    buckets.find(|bucket| read::text(bucket, ID) == Some(id))?,
                    *period,
                )
            })
            .collect();
        Some(())
    }

    async fn copilot(&self, account: &mut Account, signed_in: &mut impl FnMut()) -> Option<()> {
        const AUTH: u64 = 1;
        const QUOTA: u64 = 2;
        let launch = launch::tool(
            Harness::Copilot,
            ["--headless", "--stdio"],
            &self.environment,
        )
        .ok()?;
        let mut stream = Stream::start(&launch, &self.folder)?;
        let result = stream.copilot_request(AUTH, "auth.getStatus").await?;
        if !result.get("isAuthenticated")?.as_bool()? {
            account.state = AccountState::SignedOut;
            return Some(());
        }
        account.state = AccountState::Connected;
        signed_in();
        let result = stream.copilot_request(QUOTA, "account.getQuota").await?;
        account.quotas.extend(copilot_quota(
            result.get("quotaSnapshots")?.get("premium_interactions")?,
            time::now(),
        ));
        Some(())
    }

    async fn pi_model(&self, model: &str) -> Option<AccountState> {
        const NOT_READY_CODE: i32 = 1;
        let document = self
            .document(&["auth", "check", "--model", model, "--no-refresh", "--json"])
            .await?;
        match (read::text(&document.json()?, STATUS)?, document.code) {
            ("ready", 0) => Some(AccountState::Connected),
            ("not_ready", NOT_READY_CODE) => Some(AccountState::SignedOut),
            _ => None,
        }
    }

    /// Each model can have another provider with another account.
    async fn pi_models(&self) -> AccountState {
        let mut state = AccountState::Unavailable;
        for model in &self.models {
            match tokio::time::timeout(self.time, self.pi_model(model)).await {
                Ok(Some(AccountState::Connected)) => return AccountState::Connected,
                Ok(Some(AccountState::SignedOut)) => state = AccountState::SignedOut,
                _ => {}
            }
        }
        state
    }
}

struct Document {
    output: Vec<u8>,
    errors: Vec<u8>,
    code: i32,
}

impl Document {
    fn json(&self) -> Option<Value> {
        serde_json::from_slice(&self.output).ok()
    }
}

/// `None` if the output is too long.
async fn read_all(stream: impl tokio::io::AsyncRead + Unpin) -> Option<Vec<u8>> {
    let mut text = Vec::new();
    stream
        .take(MESSAGE_LIMIT as u64)
        .read_to_end(&mut text)
        .await
        .ok()?;
    (text.len() < MESSAGE_LIMIT).then_some(text)
}

/// A process that answers requests. `None` from a function ends the probe.
struct Stream {
    /// It lives as long as the stream, and its drop kills the group.
    _process: Process,
    input: ChildStdin,
    output: ChildStdout,
    buffer: Vec<u8>,
}

impl Stream {
    fn start(launch: &Launch, folder: &Path) -> Option<Self> {
        let mut process = Process::start(launch, folder, ErrorOutput::Discard).ok()?;
        let (input, output) = (process.take_input()?, process.take_output()?);
        Some(Self {
            _process: process,
            input,
            output,
            buffer: Vec::new(),
        })
    }

    async fn write(&mut self, text: String) -> Option<()> {
        self.input.write_all(text.as_bytes()).await.ok()
    }

    async fn send(&mut self, message: &Value) -> Option<()> {
        self.write(format!("{message}\n")).await
    }

    /// Read more bytes into the buffer.
    async fn fill(&mut self) -> Option<()> {
        if self.buffer.len() >= MESSAGE_LIMIT {
            return None;
        }
        let mut part = [0; READ_SIZE];
        let count = self
            .output
            .read(&mut part)
            .await
            .ok()
            .filter(|count| *count > 0)?;
        self.buffer.extend_from_slice(&part[..count]);
        Some(())
    }

    /// Take the next line.
    async fn message(&mut self) -> Option<Value> {
        loop {
            if let Some(end) = self.buffer.iter().position(|byte| *byte == b'\n') {
                let line: Vec<u8> = self.buffer.drain(..=end).collect();
                // A line that is not JSON is not an answer.
                return Some(serde_json::from_slice(&line).unwrap_or(Value::Null));
            }
            self.fill().await?;
        }
    }

    /// Wait for the answer. Notifications and requests of the server are not answers.
    async fn codex_result(&mut self, id: u64) -> Option<Value> {
        loop {
            let mut message = self.message().await?;
            if is_answer(&message, id) {
                return message
                    .get_mut(RESULT)
                    .filter(|result| result.is_object())
                    .map(Value::take);
            }
        }
    }

    /// The SDK server of Copilot uses headers like HTTP, and no newline after the body.
    async fn copilot_message(&mut self) -> Option<Value> {
        const LENGTH: &str = "Content-Length: ";
        const END: &[u8] = b"\r\n\r\n";
        let header = loop {
            if let Some(end) = self
                .buffer
                .windows(END.len())
                .position(|window| window == END)
            {
                break end;
            }
            self.fill().await?;
        };
        let length: usize = std::str::from_utf8(&self.buffer[..header])
            .ok()?
            .strip_prefix(LENGTH)?
            .parse()
            .ok()?;
        let start = header + END.len();
        let end = start
            .checked_add(length)
            .filter(|end| *end <= MESSAGE_LIMIT)?;
        while self.buffer.len() < end {
            self.fill().await?;
        }
        let message = serde_json::from_slice(&self.buffer[start..end]).ok()?;
        self.buffer.drain(..end);
        Some(message)
    }

    async fn copilot_request(&mut self, id: u64, method: &str) -> Option<Value> {
        let request = json!({"jsonrpc": "2.0", ID: id, METHOD: method, PARAMS: {}}).to_string();
        self.write(format!(
            "Content-Length: {}\r\n\r\n{request}",
            request.len()
        ))
        .await?;
        loop {
            let mut message = self.copilot_message().await?;
            if is_answer(&message, id) && read::text(&message, "jsonrpc") == Some("2.0") {
                return message
                    .get_mut(RESULT)
                    .filter(|result| result.is_object())
                    .map(Value::take);
            }
        }
    }
}

fn is_answer(message: &Value, id: u64) -> bool {
    read::count(message, ID) == Some(id) && message.get(METHOD).is_none()
}

fn number(value: &Value, key: &str) -> Option<f64> {
    value.get(key)?.as_f64().filter(|number| *number >= 0.0)
}

fn codex_quota(window: &Value) -> Option<Quota> {
    let minutes = read::count(window, "windowDurationMins").filter(|minutes| *minutes > 0)?;
    Some(Quota {
        percent_used: number(window, "usedPercent")?,
        period_seconds: Some(minutes.checked_mul(MINUTE)?),
        reset_at: Some(
            window
                .get("resetsAt")?
                .as_i64()
                .filter(|reset| *reset > 0)?,
        ),
        label: None,
    })
}

fn claude_quota(window: &Value, period: u64) -> Option<Quota> {
    Some(Quota {
        percent_used: number(window, "utilization")?,
        period_seconds: Some(period),
        reset_at: Some(time::parse(read::text(window, "resets_at")?)?),
        label: None,
    })
}

fn agy_quota(bucket: &Value, period: u64) -> Option<Quota> {
    let remaining = number(bucket, "remaining_fraction").filter(|remaining| *remaining <= 1.0)?;
    Some(Quota {
        percent_used: 100.0 * (1.0 - remaining),
        period_seconds: Some(period),
        reset_at: read::text(bucket, "reset_time").and_then(time::parse),
        label: None,
    })
}

/// The start and the end of the month that ends at this time. `None` if it is not midnight UTC on day one.
fn month_before(end: i64) -> Option<(i64, i64)> {
    let date = Timestamp::from_second(end)
        .ok()?
        .to_zoned(TimeZone::UTC)
        .datetime();
    if date.day() != 1 || date.time() != Time::midnight() {
        return None;
    }
    let start = date
        .checked_sub(1.month())
        .ok()?
        .to_zoned(TimeZone::UTC)
        .ok()?;
    Some((start.timestamp().as_second(), end))
}

fn copilot_quota(quota: &Value, now: i64) -> Option<Quota> {
    // A plan without a limit has a negative number here.
    number(quota, "entitlementRequests").filter(|requests| *requests > 0.0)?;
    let remaining = number(quota, "remainingPercentage").filter(|remaining| *remaining <= 100.0)?;
    // An old CLI can give the time of the request as the reset. The real reset is at the start of a month.
    let month = read::text(quota, "resetDate")
        .and_then(time::parse)
        .filter(|reset| *reset > now)
        .and_then(month_before);
    Some(Quota {
        percent_used: 100.0 - remaining,
        period_seconds: month.map(|(start, end)| end.abs_diff(start)),
        reset_at: month.map(|(_, end)| end),
        label: Some(MONTHLY_ALLOWANCE),
    })
}
