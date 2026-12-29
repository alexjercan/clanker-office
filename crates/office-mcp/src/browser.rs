//! Browser review: the browser extension makes a ticket from a comment about a web page.
//!
//! The browser starts `clanker-office-design-host`. This small program reads the address of the running app from the
//! state folder, and then moves frames between the extension and the app. Only one Office has the connection.
//!
//! A game that the user develops makes tickets on the same connection. It reads the address itself.

mod batch;
pub mod bridge;
mod comment;
mod files;
pub mod install;
pub mod native;
pub mod push;

use std::io;

use office_core::state::{Folders, StateError, StateFolder};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};

pub const EXTENSION_NAME: &str = "Clanker Office Design";
/// The extension knows this name. Browsers do not permit a hyphen here.
pub const HOST_NAME: &str = "com.clanker.office_design";
/// The file of the native host. It is in the folder of the app.
pub const HOST_PROGRAM: &str = if cfg!(windows) {
    "clanker-office-design-host.exe"
} else {
    "clanker-office-design-host"
};
/// The ID comes from the public key in the manifest of the extension.
pub const CHROMIUM_ORIGIN: &str = "chrome-extension://mjklbfloboackmijpipchdcokekachbk/";
pub const FIREFOX_ID: &str = "clanker-office-design@clanker";

const ADDRESS_FILE: &str = "bridge.json";
const LOCK_FILE: &str = "bridge.lock";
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

/// Where the native host or a game finds the app.
#[derive(Serialize, Deserialize)]
struct Address {
    port: u16,
    token: String,
}

fn state_folder(folders: &Folders) -> Result<StateFolder, StateError> {
    StateFolder::create(folders.app())
}

/// A frame has its length as a 32-bit little-endian number, and then JSON.
async fn write_frame(to: &mut (impl AsyncWrite + Unpin), message: &Value) -> io::Result<()> {
    write_payload(to, &message.to_string()).await
}

async fn write_payload(to: &mut (impl AsyncWrite + Unpin), text: &str) -> io::Result<()> {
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
