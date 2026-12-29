//! Clanker Office: `office [folder]`.

// Without this, Windows opens a terminal together with the window.
#![cfg_attr(windows, windows_subsystem = "windows")]

use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use office_app::app::App;
use office_app::window;
use office_core::resources::Resources;
use office_core::state::{Folders, resolve};
use office_core::theme::Themes;
use office_engine::{Office, OfficeOptions, Settings, idle_sleep};
use office_harnesses::environment::Environment;
use office_mcp::browser::install::BrowserFolders;
use tokio::runtime::Runtime;

const USAGE: &str = "Usage: office [folder]";
const EXTENSION: &str = "extension";

type Error = Box<dyn std::error::Error>;

#[cfg(not(windows))]
fn report(error: &str) {
    eprintln!("{error}");
}

/// The app has no terminal on Windows.
#[cfg(windows)]
fn report(error: &str) {
    use windows_sys::Win32::UI::WindowsAndMessaging::{MB_ICONERROR, MB_OK, MessageBoxW};
    eprintln!("{error}");
    let wide = |text: &str| -> Vec<u16> { text.encode_utf16().chain([0]).collect() };
    let (text, title) = (wide(error), wide("Office"));
    // SAFETY: both texts have a zero at their ends. The box needs no window.
    unsafe {
        MessageBoxW(
            std::ptr::null_mut(),
            text.as_ptr(),
            title.as_ptr(),
            MB_OK | MB_ICONERROR,
        );
    }
}

fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            report(&format!("office: {error}"));
            ExitCode::FAILURE
        }
    }
}

/// The folder of the user, and if it must open at once.
fn folder() -> Result<(PathBuf, bool), Error> {
    let mut arguments = std::env::args_os().skip(1);
    let folder = arguments.next();
    if arguments.next().is_some() {
        return Err(USAGE.into());
    }
    let path = folder.as_deref().map_or(Path::new("."), Path::new);
    let full = resolve(path)
        .map_err(|error| format!("Could not open the folder {}: {error}", path.display()))?;
    if !full.is_dir() {
        return Err(format!("This is not a folder: {}", full.display()).into());
    }
    Ok((full, folder.is_some()))
}

/// Windows sends no signals to an app with a window.
#[cfg(windows)]
#[allow(clippy::unnecessary_wraps, reason = "Unix can fail here")]
fn stop_on_signals(_: &Runtime) -> Result<Arc<AtomicBool>, Error> {
    Ok(Arc::default())
}

/// A signal ends the app like the button of the window, so that the agents stop and the state is saved.
#[cfg(unix)]
fn stop_on_signals(runtime: &Runtime) -> Result<Arc<AtomicBool>, Error> {
    use tokio::signal::unix::{SignalKind, signal};
    let stops = Arc::new(AtomicBool::new(false));
    let _runtime = runtime.enter();
    for kind in [
        SignalKind::terminate(),
        SignalKind::interrupt(),
        SignalKind::hangup(),
    ] {
        let mut signal = signal(kind)?;
        let stops = stops.clone();
        runtime.spawn(async move {
            signal.recv().await;
            stops.store(true, Ordering::Relaxed);
        });
    }
    Ok(stops)
}

fn run() -> Result<(), Error> {
    let (folder, opens) = folder()?;
    let resources = Resources::locate()?;
    let folders = Folders::from_env()?;
    let environment = Environment::inherit();
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()?;
    let stops = stop_on_signals(&runtime)?;
    let stops = || stops.load(Ordering::Relaxed);
    let idle_sleep = idle_sleep(&environment)?;
    let program = std::env::current_exe()?;

    let (mut raylib, thread) = window::open();
    let themes = match Themes::load(&resources) {
        Ok(themes) => themes,
        Err(error) => {
            window::show_error(&mut raylib, &thread, &error, stops);
            return Err(error.into());
        }
    };
    let settings: Arc<dyn office_core::api::SettingsApi> = Arc::new(Settings::start(
        folders.clone(),
        resources.clone(),
        environment.clone(),
        runtime.handle().clone(),
    )?);
    let office = Arc::new(Office::start(OfficeOptions {
        folders,
        resources: resources.clone(),
        environment,
        runtime: runtime.handle().clone(),
        idle_sleep,
        settings: Some(Arc::clone(&settings)),
        browsers: BrowserFolders::from_env(&program, resources.path(EXTENSION)),
    }));
    let mut app = App::new(office.clone(), settings, themes, folder.clone());
    if opens {
        app.open(&folder);
    }
    let result = window::run(&mut raylib, &thread, &resources, &mut app, stops);
    if let Err(error) = &result {
        window::show_error(&mut raylib, &thread, &error.to_string(), stops);
    }
    // The window goes away first. The agents can need some time to stop.
    drop(app);
    drop(raylib);
    office.shutdown();
    Ok(result?)
}
