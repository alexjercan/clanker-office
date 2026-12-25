use std::process::ExitCode;

use office_core::resources::Resources;
use raylib::prelude::{Color, Image};

const ROOM: &str = "assets/office/room.png";

fn main() -> ExitCode {
    match describe() {
        Ok(text) => {
            println!("{text}");
            ExitCode::SUCCESS
        }
        Err(error) => {
            eprintln!("office: {error}");
            ExitCode::FAILURE
        }
    }
}

/// Until the window exists, read the room picture to check the resources and Raylib.
fn describe() -> Result<String, Box<dyn std::error::Error>> {
    let resources = Resources::locate()?;
    let path = resources.path(ROOM);
    let mut room = Image::load_image(&path.to_string_lossy())?;
    room.color_replace(Color::BLACK, Color::BLACK);
    Ok(format!(
        "{}\nRoom: {} x {} pixels",
        resources.root().display(),
        room.width(),
        room.height()
    ))
}
