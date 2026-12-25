//! Strict reading of JSON files.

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
