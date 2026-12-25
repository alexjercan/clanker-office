//! The program between the browser and the app. The browser starts it for the extension.

use std::ffi::OsString;
use std::process::ExitCode;

use office_core::json;
use office_core::state::{Folders, StateFolder};
use serde_json::json;
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};
use tokio::net::TcpStream;

use super::{
    ADDRESS_FILE, Address, CHROMIUM_ORIGIN, FIREFOX_ID, TOKEN_LENGTH, hello, key, write_frame,
};

const NOT_RUNNING: &str =
    "Clanker and the Office are not running. Start one of them and try again.";
const WRONG_CALLER: &str = "This host accepts only the Clanker Review extension.";
const CHUNK: usize = 64 << 10;

/// Chromium gives the origin first. Firefox gives the path of the manifest, and then the ID of the extension.
fn is_extension(arguments: &[OsString]) -> bool {
    arguments
        .first()
        .is_some_and(|text| text == CHROMIUM_ORIGIN)
        || arguments.get(1).is_some_and(|text| text == FIREFOX_ID)
}

/// A missing or a damaged file means that no app runs.
fn read_address(folders: &Folders) -> Option<Address> {
    let data = StateFolder::open(folders.clanker())
        .ok()??
        .read(ADDRESS_FILE)
        .ok()??;
    let address: Address = json::parse(&data).ok()?;
    (address.port > 0 && address.token.len() == TOKEN_LENGTH).then_some(address)
}

async fn connect(folders: &Folders) -> Option<TcpStream> {
    let address = read_address(folders)?;
    let mut app = TcpStream::connect((std::net::Ipv4Addr::LOCALHOST, address.port))
        .await
        .ok()?;
    write_frame(&mut app, &hello(&address.token)).await.ok()?;
    Some(app)
}

/// Move data until one side ends.
async fn relay(from: &mut (impl AsyncRead + Unpin), to: &mut (impl AsyncWrite + Unpin)) {
    let mut chunk = vec![0; CHUNK];
    while let Ok(count) = from.read(&mut chunk).await {
        if count == 0 || to.write_all(&chunk[..count]).await.is_err() || to.flush().await.is_err() {
            return;
        }
    }
}

/// `arguments` does not have the name of the program.
pub async fn run(
    arguments: &[OsString],
    folders: Option<Folders>,
    mut input: impl AsyncRead + Unpin,
    mut output: impl AsyncWrite + Unpin,
) -> ExitCode {
    let app = if is_extension(arguments) {
        match folders {
            Some(folders) => connect(&folders).await.ok_or(NOT_RUNNING),
            None => Err(NOT_RUNNING),
        }
    } else {
        Err(WRONG_CALLER)
    };
    match app {
        Ok(mut app) => {
            let (mut from_app, mut to_app) = app.split();
            tokio::select! {
                () = relay(&mut input, &mut to_app) => {}
                () = relay(&mut from_app, &mut output) => {}
            }
            ExitCode::SUCCESS
        }
        Err(error) => {
            let message = json!({key::TYPE: key::ERROR, key::ERROR: error});
            // Without an open output there is nobody to tell.
            let _ = write_frame(&mut output, &message).await;
            ExitCode::FAILURE
        }
    }
}
