//! The native messaging host of the Clanker Review extension.

use std::process::ExitCode;

use office_core::state::Folders;
use office_mcp::browser::native;

fn main() -> ExitCode {
    let runtime = match tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
    {
        Ok(runtime) => runtime,
        Err(error) => {
            eprintln!("Could not start: {error}.");
            return ExitCode::FAILURE;
        }
    };
    let arguments: Vec<_> = std::env::args_os().skip(1).collect();
    let code = runtime.block_on(native::run(
        &arguments,
        Folders::from_env().ok(),
        tokio::io::stdin(),
        tokio::io::stdout(),
    ));
    // The thread that reads the input can wait forever. Do not wait for it.
    runtime.shutdown_background();
    code
}
