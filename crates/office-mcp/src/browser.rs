//! Browser review: the browser extension sends a comment about a web page to an agent.
//!
//! The browser starts `clanker-browser-host`. This small program reads the address of the running app from the state
//! folder, and then moves frames between the extension and the app. Clanker and the Office share the files, so only one
//! app has the connection.

pub mod bridge;
pub mod install;
pub mod native;
pub mod prompt;

use std::io;

use office_core::state::{Folders, StateError, StateFolder};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};

/// The extension knows this name.
pub const HOST_NAME: &str = "com.clanker.review";
pub const CHROMIUM_ORIGIN: &str = "chrome-extension://jmonmdfmfkbjgekejhagfofcmlocpjdg/";
pub const FIREFOX_ID: &str = "clanker-review@clanker";

const ADDRESS_FILE: &str = "browser.json";
const LOCK_FILE: &str = "browser.lock";
const TOKEN_LENGTH: usize = 48;
const FRAME_MAX: usize = 12 << 20;
/// The first frame has only the token.
const HELLO_MAX: usize = 256;

mod key {
    pub const TYPE: &str = "type";
    pub const TOKEN: &str = "token";
    pub const ERROR: &str = "error";
}
const HELLO: &str = "hello";

/// Where the native host finds the app.
#[derive(Serialize, Deserialize)]
struct Address {
    port: u16,
    token: String,
}

fn state_folder(folders: &Folders) -> Result<StateFolder, StateError> {
    StateFolder::create(folders.clanker())
}

/// A frame has its length as a 32-bit little-endian number, and then JSON.
async fn write_frame(to: &mut (impl AsyncWrite + Unpin), message: &Value) -> io::Result<()> {
    let text = message.to_string();
    let length = u32::try_from(text.len())
        .ok()
        .filter(|length| *length as usize <= FRAME_MAX)
        .ok_or(io::ErrorKind::InvalidData)?;
    to.write_all(&length.to_le_bytes()).await?;
    to.write_all(text.as_bytes()).await?;
    to.flush().await
}

/// `None` at the end of the input.
async fn read_frame(
    from: &mut (impl AsyncRead + Unpin),
    max: usize,
) -> io::Result<Option<Vec<u8>>> {
    let mut length = [0; 4];
    match from.read_exact(&mut length).await {
        Err(error) if error.kind() == io::ErrorKind::UnexpectedEof => return Ok(None),
        result => result?,
    };
    let length = u32::from_le_bytes(length) as usize;
    if length > max {
        return Err(io::ErrorKind::InvalidData.into());
    }
    let mut data = vec![0; length];
    from.read_exact(&mut data).await?;
    Ok(Some(data))
}

fn hello(token: &str) -> Value {
    json!({key::TYPE: HELLO, key::TOKEN: token})
}
