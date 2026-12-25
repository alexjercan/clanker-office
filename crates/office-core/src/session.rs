//! Session IDs of the command line tools.

use std::fmt;

use serde::{Deserialize, Serialize};
use thiserror::Error;

use crate::harness::Harness;

const UUID_LENGTH: usize = 36;
const UUID_HYPHENS: [usize; 4] = [8, 13, 18, 23];
const AGY_ID_MAX: usize = 255;

#[derive(Clone, Debug, PartialEq, Eq, Error)]
#[error("Saved provider session ID is missing or invalid")]
pub struct SessionIdError;

/// An ID that is valid for its harness. Only AGY uses IDs that are not lowercase UUIDs.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct SessionId(String);

fn is_uuid(id: &str) -> bool {
    id.len() == UUID_LENGTH
        && id.bytes().enumerate().all(|(i, c)| {
            if UUID_HYPHENS.contains(&i) {
                c == b'-'
            } else {
                matches!(c, b'0'..=b'9' | b'a'..=b'f')
            }
        })
}

impl SessionId {
    pub fn parse(harness: Harness, id: &str) -> Result<Self, SessionIdError> {
        let valid = match harness {
            Harness::Agy => {
                (1..=AGY_ID_MAX).contains(&id.len()) && id.bytes().all(|c| c > b' ' && c != 127)
            }
            _ => is_uuid(id),
        };
        if valid {
            Ok(Self(id.to_owned()))
        } else {
            Err(SessionIdError)
        }
    }

    /// Keep the text from a state file. A bad ID must give an error at the start of the tool.
    /// It must never start a new conversation without a message.
    pub fn from_saved(id: impl Into<String>) -> Self {
        Self(id.into())
    }

    /// Check a saved ID again, because a file can be damaged.
    pub fn is_valid_for(&self, harness: Harness) -> bool {
        Self::parse(harness, &self.0).is_ok()
    }

    /// A random UUID of version 4.
    pub fn random() -> Result<Self, getrandom::Error> {
        let mut bytes = [0u8; 16];
        getrandom::fill(&mut bytes)?;
        bytes[6] = (bytes[6] & 15) | 0x40;
        bytes[8] = (bytes[8] & 63) | 0x80;
        let mut id = String::with_capacity(UUID_LENGTH);
        for byte in bytes {
            if UUID_HYPHENS.contains(&id.len()) {
                id.push('-');
            }
            id.push_str(&format!("{byte:02x}"));
        }
        Ok(Self(id))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for SessionId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn random_ids_are_valid_uuids() {
        let id = SessionId::random().unwrap();
        assert_eq!(
            SessionId::parse(Harness::Claude, id.as_str()),
            Ok(id.clone())
        );
        assert_eq!(id.as_str().as_bytes()[14], b'4');
        assert_ne!(id, SessionId::random().unwrap());
    }

    #[test]
    fn each_harness_has_its_rule() {
        let opaque = "agy_session:42";
        assert!(SessionId::parse(Harness::Agy, opaque).is_ok());
        assert!(SessionId::parse(Harness::Codex, opaque).is_err());
        assert!(SessionId::parse(Harness::Agy, "a b").is_err());
        assert!(SessionId::parse(Harness::Agy, "").is_err());
        assert!(SessionId::parse(Harness::Agy, &"a".repeat(256)).is_err());
        assert!(SessionId::parse(Harness::Pi, "01234567-89AB-cdef-0123-456789abcdef").is_err());
    }
}
