//! The five command line tools, their models and their thinking levels.

use std::fmt;
use std::str::FromStr;

use serde::{Deserialize, Serialize};
use thiserror::Error;

/// Pi model IDs have the form `provider/model`.
pub const PI_MODEL_SEPARATOR: char = '/';
pub const AUTO_COMPACT_DEFAULT: u32 = 250_000;
pub const AUTO_COMPACT_MAX: u32 = 1_000_000_000;
const TOKENS_PER_K: u32 = 1_000;
const TOKENS_PER_M: u32 = 1_000_000;

#[derive(Clone, Debug, PartialEq, Eq, Error)]
pub enum ConfigError {
    #[error("Unknown harness \"{0}\".")]
    Harness(String),
    #[error("Unknown thinking level \"{0}\".")]
    Thinking(String),
    #[error("{0} does not have the thinking level {1}.")]
    ThinkingNotAvailable(&'static str, &'static str),
    #[error("Enter a Pi model ID in provider/model format.")]
    PiModel,
    #[error("Enter a valid model ID.")]
    Model,
    #[error("Enter a token count such as 250000, 250K or 1M. The maximum is 1000M.")]
    Threshold,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Harness {
    Pi,
    Claude,
    Agy,
    Codex,
    Copilot,
}

impl Harness {
    /// In the order of the hire form.
    pub const ALL: [Self; 5] = [
        Self::Pi,
        Self::Claude,
        Self::Agy,
        Self::Codex,
        Self::Copilot,
    ];

    pub const fn id(self) -> &'static str {
        match self {
            Self::Pi => "pi",
            Self::Claude => "claude",
            Self::Agy => "agy",
            Self::Codex => "codex",
            Self::Copilot => "copilot",
        }
    }

    pub const fn label(self) -> &'static str {
        match self {
            Self::Pi => "Pi",
            Self::Claude => "Claude Code",
            Self::Agy => "AGY",
            Self::Codex => "Codex",
            Self::Copilot => "GitHub Copilot",
        }
    }

    pub const fn levels(self) -> &'static [Thinking] {
        use Thinking::*;
        match self {
            Self::Pi => &[Off, Minimal, Low, Medium, High, XHigh, Max],
            Self::Claude | Self::Codex => &[Low, Medium, High, XHigh, Max],
            Self::Agy => &[Low, Medium, High, XHigh],
            Self::Copilot => &[Default, Low, Medium, High, XHigh, Max],
        }
    }

    /// The company of the model. For Pi it is the first part of the model ID.
    pub fn model_provider(self, model: &str) -> &str {
        match self {
            Self::Pi => model
                .split_once(PI_MODEL_SEPARATOR)
                .map_or("", |(provider, _)| provider),
            Self::Claude => "anthropic",
            Self::Agy => "google",
            Self::Codex => "openai",
            Self::Copilot => "github",
        }
    }

    /// Clanker chooses the session ID for these tools.
    pub const fn needs_client_session(self) -> bool {
        matches!(self, Self::Claude | Self::Pi)
    }

    /// Copilot cannot copy a session.
    pub const fn can_fork(self) -> bool {
        !matches!(self, Self::Copilot)
    }

    pub fn check_model(self, model: &str) -> Result<(), ConfigError> {
        let error = || {
            if self == Self::Pi {
                ConfigError::PiModel
            } else {
                ConfigError::Model
            }
        };
        if model.is_empty()
            || model.starts_with('-')
            || model.bytes().any(|c| c <= b' ' || c == 127)
        {
            return Err(error());
        }
        if self == Self::Pi {
            let (provider, name) = model.split_once(PI_MODEL_SEPARATOR).ok_or_else(error)?;
            if provider.is_empty() || name.is_empty() || name.starts_with('-') {
                return Err(error());
            }
        }
        Ok(())
    }
}

impl fmt::Display for Harness {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.id())
    }
}

impl FromStr for Harness {
    type Err = ConfigError;

    fn from_str(text: &str) -> Result<Self, ConfigError> {
        Self::ALL
            .into_iter()
            .find(|harness| harness.id() == text)
            .ok_or_else(|| ConfigError::Harness(text.to_owned()))
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Thinking {
    Default,
    Off,
    Minimal,
    Low,
    Medium,
    High,
    XHigh,
    Max,
}

impl Thinking {
    pub const ALL: [Self; 8] = [
        Self::Default,
        Self::Off,
        Self::Minimal,
        Self::Low,
        Self::Medium,
        Self::High,
        Self::XHigh,
        Self::Max,
    ];

    pub const fn id(self) -> &'static str {
        match self {
            Self::Default => "default",
            Self::Off => "off",
            Self::Minimal => "minimal",
            Self::Low => "low",
            Self::Medium => "medium",
            Self::High => "high",
            Self::XHigh => "xhigh",
            Self::Max => "max",
        }
    }

    pub const fn label(self) -> &'static str {
        match self {
            Self::Default => "Default",
            Self::Off => "Off",
            Self::Minimal => "Minimal",
            Self::Low => "Low",
            Self::Medium => "Medium",
            Self::High => "High",
            Self::XHigh => "XHigh",
            Self::Max => "Max",
        }
    }
}

impl fmt::Display for Thinking {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.id())
    }
}

impl FromStr for Thinking {
    type Err = ConfigError;

    fn from_str(text: &str) -> Result<Self, ConfigError> {
        Self::ALL
            .into_iter()
            .find(|level| level.id() == text)
            .ok_or_else(|| ConfigError::Thinking(text.to_owned()))
    }
}

/// What an agent runs. Create it with `new`, so that it is always valid.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(try_from = "RawConfig")]
pub struct AgentConfig {
    harness: Harness,
    model: String,
    thinking: Thinking,
}

#[derive(Deserialize)]
struct RawConfig {
    harness: Harness,
    model: String,
    thinking: Thinking,
}

impl TryFrom<RawConfig> for AgentConfig {
    type Error = ConfigError;

    fn try_from(raw: RawConfig) -> Result<Self, ConfigError> {
        Self::new(raw.harness, raw.model, raw.thinking)
    }
}

impl AgentConfig {
    pub fn new(
        harness: Harness,
        model: impl Into<String>,
        thinking: Thinking,
    ) -> Result<Self, ConfigError> {
        let model = model.into();
        harness.check_model(&model)?;
        if !harness.levels().contains(&thinking) {
            return Err(ConfigError::ThinkingNotAvailable(
                harness.label(),
                thinking.label(),
            ));
        }
        Ok(Self {
            harness,
            model,
            thinking,
        })
    }

    pub fn harness(&self) -> Harness {
        self.harness
    }

    pub fn model(&self) -> &str {
        &self.model
    }

    pub fn thinking(&self) -> Thinking {
        self.thinking
    }

    pub fn model_provider(&self) -> &str {
        self.harness.model_provider(&self.model)
    }
}

/// Read a token count such as 250000, 250K or 1M. Blank text is zero, which means off.
pub fn parse_threshold(text: &str) -> Result<u32, ConfigError> {
    let text = text.trim();
    if text.is_empty() {
        return Ok(0);
    }
    let (digits, unit) = match text.as_bytes()[text.len() - 1] {
        b'K' | b'k' => (&text[..text.len() - 1], TOKENS_PER_K),
        b'M' | b'm' => (&text[..text.len() - 1], TOKENS_PER_M),
        _ => (text, 1),
    };
    if digits.is_empty() || !digits.bytes().all(|c| c.is_ascii_digit()) {
        return Err(ConfigError::Threshold);
    }
    digits
        .parse::<u32>()
        .ok()
        .and_then(|tokens| tokens.checked_mul(unit))
        .filter(|tokens| *tokens <= AUTO_COMPACT_MAX)
        .ok_or(ConfigError::Threshold)
}

pub fn threshold_text(threshold: u32) -> String {
    if threshold.is_multiple_of(TOKENS_PER_M) {
        format!("{}M", threshold / TOKENS_PER_M)
    } else if threshold.is_multiple_of(TOKENS_PER_K) {
        format!("{}K", threshold / TOKENS_PER_K)
    } else {
        threshold.to_string()
    }
}

/// How much of the context window is used.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ContextUsage {
    /// `None` when the tool does not know the number, for example after a compaction.
    pub used: Option<u64>,
    /// Zero means that no usage is known.
    pub capacity: u64,
}

/// The text of the context meter.
#[derive(Clone, Debug, PartialEq)]
pub struct ContextText {
    pub text: String,
    /// It can be above 100.
    pub percent: f64,
}

fn tokens_text(tokens: u64) -> String {
    let (value, digits, unit) = match tokens {
        0..=999 => return tokens.to_string(),
        1_000..=999_999 => (tokens as f64 / 1e3, 1, "K"),
        _ => (tokens as f64 / 1e6, 2, "M"),
    };
    let number = format!("{value:.digits$}");
    format!(
        "{}{unit}",
        number.trim_end_matches('0').trim_end_matches('.')
    )
}

impl ContextUsage {
    /// Measure against the compaction threshold if there is one.
    pub fn describe(&self, harness: Harness, compact_threshold: u32) -> ContextText {
        let limit = if compact_threshold > 0 {
            u64::from(compact_threshold)
        } else {
            self.capacity
        };
        if limit == 0 {
            return ContextText {
                text: "n/a".into(),
                percent: 0.0,
            };
        }
        let total = tokens_text(limit);
        let Some(used) = self.used.filter(|_| self.capacity > 0) else {
            return ContextText {
                text: format!("n/a / {total}"),
                percent: 0.0,
            };
        };
        let mut percent = 100.0 * used as f64 / limit as f64;
        if percent < 100.0 {
            percent = (percent + 0.5).floor();
        }
        // Pi estimates its usage.
        let estimate = if harness == Harness::Pi { "~" } else { "" };
        ContextText {
            text: format!("{estimate}{} / {total} ({percent:.0}%)", tokens_text(used)),
            percent,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ids_round_trip() {
        for harness in Harness::ALL {
            assert_eq!(harness.id().parse(), Ok(harness));
            assert_eq!(
                serde_json::to_string(&harness).unwrap(),
                format!("\"{harness}\"")
            );
        }
        for level in Thinking::ALL {
            assert_eq!(level.id().parse(), Ok(level));
            assert_eq!(
                serde_json::to_string(&level).unwrap(),
                format!("\"{level}\"")
            );
        }
        assert!("other".parse::<Harness>().is_err());
    }

    #[test]
    fn configurations_are_checked() {
        use Harness::*;
        for (harness, model, thinking, ok) in [
            (Claude, "opus", Thinking::Max, true),
            (Claude, "opus", Thinking::Off, false),
            (Claude, "-opus", Thinking::Max, false),
            (Claude, "two words", Thinking::Max, false),
            (Claude, "", Thinking::Max, false),
            (Pi, "gemma/a/b", Thinking::Off, true),
            (Pi, "gemma", Thinking::Off, false),
            (Pi, "/model", Thinking::Off, false),
            (Pi, "gemma/", Thinking::Off, false),
            (Pi, "gemma/-x", Thinking::Off, false),
            (Agy, "gemini-4-neon", Thinking::Max, false),
            (Copilot, "auto", Thinking::Default, true),
            (Codex, "gpt-6-luna", Thinking::Default, false),
        ] {
            assert_eq!(
                AgentConfig::new(harness, model, thinking).is_ok(),
                ok,
                "{harness} {model} {thinking}"
            );
        }
        assert_eq!(Pi.model_provider("gemma/a/b"), "gemma");
        assert_eq!(Codex.model_provider("x"), "openai");
        let bad = r#"{"harness":"pi","model":"x","thinking":"low"}"#;
        assert!(serde_json::from_str::<AgentConfig>(bad).is_err());
    }

    #[test]
    fn thresholds_have_units() {
        for (text, tokens) in [
            ("", 0),
            (" 250k ", 250_000),
            ("1M", 1_000_000),
            ("1000M", AUTO_COMPACT_MAX),
            ("7", 7),
        ] {
            assert_eq!(parse_threshold(text), Ok(tokens), "{text}");
        }
        for text in ["K", "1001M", "1.5M", "-1", "+1", "9999999999", "1 K"] {
            assert!(parse_threshold(text).is_err(), "{text}");
        }
        assert_eq!(threshold_text(250_000), "250K");
        assert_eq!(threshold_text(2_000_000), "2M");
        assert_eq!(threshold_text(1_234), "1234");
        assert_eq!(threshold_text(0), "0M");
    }

    #[test]
    fn context_text_shows_used_and_limit() {
        let usage = |used, capacity| ContextUsage { used, capacity };
        let text =
            |usage: ContextUsage, harness, threshold| usage.describe(harness, threshold).text;
        assert_eq!(text(usage(None, 0), Harness::Pi, 0), "n/a");
        assert_eq!(text(usage(None, 0), Harness::Pi, 250_000), "n/a / 250K");
        assert_eq!(text(usage(None, 9), Harness::Pi, 0), "n/a / 9");
        assert_eq!(
            text(usage(Some(12_340), 200_000), Harness::Pi, 0),
            "~12.3K / 200K (6%)"
        );
        assert_eq!(
            text(
                usage(Some(1_250_000), 2_000_000),
                Harness::Claude,
                1_000_000
            ),
            "1.25M / 1M (125%)"
        );
        assert_eq!(
            usage(Some(249_999), 1_000_000)
                .describe(Harness::Claude, 250_000)
                .percent,
            100.0
        );
    }
}
