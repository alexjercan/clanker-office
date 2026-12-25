use std::process::ExitCode;

use office_core::resources::Resources;

#[link(name = "raylib")]
unsafe extern "C" {
    fn GetRandomValue(min: i32, max: i32) -> i32;
}

fn main() -> ExitCode {
    // SAFETY: the function has no pointers and no preconditions.
    let _ = unsafe { GetRandomValue(0, 1) };
    match Resources::locate() {
        Ok(resources) => {
            println!("{}", resources.root().display());
            ExitCode::SUCCESS
        }
        Err(error) => {
            eprintln!("office: {error}");
            ExitCode::FAILURE
        }
    }
}
