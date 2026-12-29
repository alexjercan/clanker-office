//! The program between the browser and the app. The browser starts it for the extension.

use std::ffi::OsString;
use std::process::ExitCode;

use office_core::json;
use office_core::state::{Folders, StateFolder};
use serde_json::json;
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};
use tokio::net::TcpStream;

use super::{
    ADDRESS_FILE, Address, CHROMIUM_ORIGIN, FIREFOX_ID, FRAME_MAX, TOKEN_LENGTH, hello, key,
    read_frame, write_frame,
};

const NOT_RUNNING: &str = "The Office is not running. Start it and try again.";
const WRONG_CALLER: &str = "This host accepts only the Clanker Office Design extension.";
const CHUNK: usize = 64 << 10;

/// Chromium gives the origin first. On Windows, `--parent-window=...` comes after it. Firefox gives the path of the
/// manifest, and then the ID of the extension.
fn is_extension(arguments: &[OsString]) -> bool {
    match arguments {
        [origin, ..] if origin == CHROMIUM_ORIGIN => true,
        [_, id, ..] => id == FIREFOX_ID,
        _ => false,
    }
}

/// A missing or a damaged file means that no app runs.
fn read_address(folders: &Folders) -> Option<Address> {
    let data = StateFolder::open(folders.app())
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

/// Forward browser frames without granting access to the direct TCP controls.
async fn relay_browser(from: &mut (impl AsyncRead + Unpin), to: &mut (impl AsyncWrite + Unpin)) {
    while let Ok(Some(frame)) = read_frame(from, FRAME_MAX).await {
        let message: serde_json::Value = serde_json::from_slice(&frame).unwrap_or_default();
        if message[key::TYPE]
            .as_str()
            .is_some_and(super::push::is_control)
        {
            return;
        }
        let length = u32::try_from(frame.len()).expect("frame limit fits in u32");
        if to.write_all(&length.to_le_bytes()).await.is_err()
            || to.write_all(&frame).await.is_err()
            || to.flush().await.is_err()
        {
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
                () = relay_browser(&mut input, &mut to_app) => {}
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_our_extension_can_call() {
        const PARENT: &str = "--parent-window=0";
        let is_ours = |arguments: &[&str]| {
            let arguments: Vec<_> = arguments.iter().map(OsString::from).collect();
            is_extension(&arguments)
        };
        assert!(is_ours(&[CHROMIUM_ORIGIN]));
        assert!(is_ours(&[CHROMIUM_ORIGIN, PARENT]));
        assert!(is_ours(&[r"C:\data\host.json", FIREFOX_ID]));
        // The first two are the extension of Clanker.
        for wrong in [
            &[
                "chrome-extension://jmonmdfmfkbjgekejhagfofcmlocpjdg/",
                PARENT,
            ][..],
            &["/host.json", "clanker-review@clanker"],
            &["chrome-extension://other/", PARENT],
            &[PARENT, CHROMIUM_ORIGIN],
            &[CHROMIUM_ORIGIN.trim_end_matches('/'), PARENT],
            &[FIREFOX_ID],
            &[PARENT],
            &[],
        ] {
            assert!(!is_ours(wrong), "{wrong:?}");
        }
    }
}
