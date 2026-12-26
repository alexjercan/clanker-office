//! Strict reading of JSON files.

use serde::Deserialize;
use serde::de::DeserializeOwned;

/// Parse a file. The error names the field, for example `agents[2].desk: 9 is not from 1 to 8`.
pub fn parse<T: DeserializeOwned>(data: &[u8]) -> Result<T, String> {
    let mut reader = serde_json::Deserializer::from_slice(data);
    let value = serde_path_to_error::deserialize(&mut reader).map_err(|error| {
        let field = error.path().to_string();
        let problem = error.into_inner();
        if field == "." {
            problem.to_string()
        } else {
            format!("{field}: {problem}")
        }
    })?;
    reader.end().map_err(|error| error.to_string())?;
    Ok(value)
}

/// Check the `version` of a file before the other fields. Another version is no damage, so nothing may repair it.
/// Data without a readable version gives no error here.
pub fn check_version(data: &[u8], known: u32) -> Result<(), String> {
    #[derive(Deserialize)]
    struct Version {
        version: u64,
    }
    match serde_json::from_slice(data) {
        Ok(Version { version }) if version != u64::from(known) => {
            Err(format!("version: {version} is not supported. Use {known}."))
        }
        _ => Ok(()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_another_version_is_an_error() {
        let check = |text: &str| check_version(text.as_bytes(), 2);
        assert_eq!(check(r#"{"version":2,"other":[]}"#), Ok(()));
        for damaged in ["", "[]", "{}", r#"{"version":"1"}"#, r#"{"version":1,"#] {
            assert_eq!(check(damaged), Ok(()), "{damaged}");
        }
        let error = |version| Err(format!("version: {version} is not supported. Use 2."));
        assert_eq!(check(r#"{"version":1,"other":[]}"#), error(1));
        assert_eq!(check(r#"{"version":3}"#), error(3));
    }
}
