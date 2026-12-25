//! The private key of one agent for the MCP server.

use std::borrow::Cow;
use std::fmt;

/// The start of the `Authorization` header.
pub const BEARER: &str = "Bearer ";
const SECRET_BYTES: usize = 32;
const HIDDEN: char = '*';

/// A random token. It must never reach the user interface, a transcript or a log.
#[derive(Clone, PartialEq, Eq)]
pub struct Credential(String);

impl Credential {
    pub fn issue() -> Result<Self, getrandom::Error> {
        let mut secret = [0; SECRET_BYTES];
        getrandom::fill(&mut secret)?;
        Ok(Self(
            secret.iter().map(|byte| format!("{byte:02x}")).collect(),
        ))
    }

    /// The value of the `Authorization` header.
    pub fn authorization(&self) -> String {
        format!("{BEARER}{}", self.0)
    }

    /// Compare a header in constant time.
    pub fn accepts(&self, authorization: &str) -> bool {
        let Some(token) = authorization.strip_prefix(BEARER) else {
            return false;
        };
        let differences = token
            .bytes()
            .zip(self.0.bytes())
            .fold(0, |sum, (a, b)| sum | (a ^ b));
        token.len() == self.0.len() && differences == 0
    }

    pub fn is_in(&self, text: &str) -> bool {
        text.contains(&self.0)
    }

    /// The length of the end of the text that can be the start of the token. Streamed text can split a token.
    pub fn open_end(&self, text: impl AsRef<[u8]>) -> usize {
        let text = text.as_ref();
        (1..self.0.len().min(text.len() + 1))
            .rev()
            .find(|length| text.ends_with(&self.0.as_bytes()[..*length]))
            .unwrap_or(0)
    }

    /// Replace each byte of the token with `*`. The data can have invalid UTF-8.
    pub fn redact_bytes(&self, data: &mut [u8]) {
        let secret = self.0.as_bytes();
        let mut start = 0;
        while let Some(found) = data[start..]
            .windows(secret.len())
            .position(|part| part == secret)
        {
            let end = start + found + secret.len();
            data[start + found..end].fill(HIDDEN as u8);
            start = end;
        }
    }

    /// Replace each character of the token with `*`.
    pub fn redact<'a>(&self, text: &'a str) -> Cow<'a, str> {
        if !self.is_in(text) {
            return Cow::Borrowed(text);
        }
        let stars: String = std::iter::repeat_n(HIDDEN, self.0.len()).collect();
        Cow::Owned(text.replace(&self.0, &stars))
    }

    /// Remove the token from all texts and keys of a JSON value.
    pub fn redact_json(&self, value: &mut serde_json::Value) {
        use serde_json::Value;
        match value {
            Value::String(text) => {
                if let Cow::Owned(hidden) = self.redact(text) {
                    *text = hidden;
                }
            }
            Value::Array(items) => items.iter_mut().for_each(|item| self.redact_json(item)),
            Value::Object(fields) => {
                if fields.keys().any(|key| self.is_in(key)) {
                    *fields = std::mem::take(fields)
                        .into_iter()
                        .map(|(key, value)| (self.redact(&key).into_owned(), value))
                        .collect();
                }
                fields.values_mut().for_each(|item| self.redact_json(item));
            }
            Value::Null | Value::Bool(_) | Value::Number(_) => {}
        }
    }
}

impl fmt::Debug for Credential {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Credential(*)")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn tokens_are_random_and_checked() {
        let (one, two) = (Credential::issue().unwrap(), Credential::issue().unwrap());
        assert_eq!(one.authorization().len(), BEARER.len() + 64);
        assert!(one.accepts(&one.authorization()));
        assert!(!one.accepts(&two.authorization()));
        assert!(!one.accepts(&one.0));
        assert!(!one.accepts(&one.authorization()[..70]));
        assert!(!one.accepts(BEARER));
    }

    #[test]
    fn a_token_between_other_bytes_is_hidden() {
        let secret = Credential("abc".to_owned());
        let mut data = b"\xffabcabc ab".to_vec();
        secret.redact_bytes(&mut data);
        assert_eq!(data, b"\xff****** ab");
        assert_eq!(secret.open_end(&data), 2);
    }

    #[test]
    fn a_split_token_is_found() {
        let secret = Credential("abcabd".to_owned());
        for (text, open) in [
            ("", 0),
            ("x", 0),
            ("xa", 1),
            ("xabcab", 5),
            ("abcabd", 0),
            ("xabcabc", 3),
        ] {
            assert_eq!(secret.open_end(text), open, "{text}");
        }
    }

    #[test]
    fn the_token_is_never_shown() {
        let secret = Credential::issue().unwrap();
        let token = secret.0.clone();
        assert!(!format!("{secret:?}").contains(&token));
        let hidden = secret.redact(&format!("a {token} b")).into_owned();
        assert_eq!(hidden, format!("a {} b", "*".repeat(64)));
        let mut value = json!({"a": [secret.authorization()], token.clone(): {"b": 1}});
        secret.redact_json(&mut value);
        assert!(!value.to_string().contains(&token));
        assert_eq!(value["a"][0], format!("Bearer {}", "*".repeat(64)));
    }
}
