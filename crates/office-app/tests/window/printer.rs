//! The printer and its window.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::thread::sleep;

use office_core::harness::Harness;
use office_core::ids::FileId;
use office_core::printer::{
    FILES_FOLDER, FileList, FileOwner, PRINTER_FILE, RETENTION_SECONDS, StoredFile,
};
use serde_json::json;

use crate::drop::drop_files;
use crate::screen::*;
use crate::tickets::{self, PANE, changes, image_size, png, wait_ticket};
use crate::world::*;

const PREVIEW: (u32, u32) = (611, 288);
const FIRST_USE: (u32, u32) = (534, 206);
/// The image in the text of a ticket. In the printer, this place is in the preview.
const TICKET_IMAGE: (u32, u32) = (515, 264);
/// The buttons of a file that no ticket uses.
const DELETE: (u32, u32) = (513, 372);
const KEEP: (u32, u32) = (683, 372);
const OPEN: (u32, u32) = (725, 372);
const YES_DELETE: (u32, u32) = (704, 372);

pub fn stored(world: &World) -> FileList {
    let data = fs::read(world.state(&world.project()).join(PRINTER_FILE));
    data.map_or_else(
        |_| FileList::default(),
        |data| FileList::parse(&data).unwrap(),
    )
}

pub fn copy_path(world: &World, file: &StoredFile) -> PathBuf {
    let folder = world.state(&world.project()).join(FILES_FOLDER);
    folder.join(file.copy_name())
}

fn wait_file(
    world: &World,
    id: u32,
    what: &str,
    is_it: impl Fn(&StoredFile) -> bool,
) -> Arc<StoredFile> {
    let id = FileId::new(id).unwrap();
    until(what, || {
        stored(world).get(id).filter(|file| is_it(file)).cloned()
    })
}

fn open(screen: &Screen) {
    screen.click(PRINTER);
    screen.wait_window();
    sleep(MOMENT);
}

pub fn restart(world: &World, screen: &mut Screen, app: &mut Running) {
    end(world, app);
    *app = start(world, screen);
    screen.find_window(TITLE);
    screen.wait_room();
}

/// The file stays without the original, also after a new start.
#[test]
fn a_file_of_an_agent_stays_in_the_printer() {
    let (world, mut screen, mut app) = office(&[form("Boss", Harness::Agy, None)]);
    let opened = world.path("opened");
    let script = format!("#!/bin/sh\nprintf %s \"$1\" > '{}'\n", opened.display());
    world.install("xdg-open", &script);
    let mcp = wake_boss(&world, &screen, Harness::Agy);
    let original = world.project().join("notes.txt");
    fs::write(&original, "Some notes\n").unwrap();
    mcp.ok("attach_files", json!({"paths": [original]}));
    fs::remove_file(&original).unwrap();
    open(&screen);
    screen.save("printer");
    screen.click(OPEN);
    let shown = until("the default application starts", || {
        fs::read_to_string(&opened)
            .ok()
            .filter(|path| !path.is_empty())
    });
    let file = wait_file(&world, 1, "the file is saved", |_| true);
    assert_eq!(Path::new(&shown), copy_path(&world, &file));
    assert_eq!(fs::read(&shown).unwrap(), b"Some notes\n");

    screen.click(KEEP);
    let file = wait_file(&world, 1, "the file stays", |file| file.kept);
    assert_eq!(file.expires_at(), None);
    sleep(MOMENT);
    screen.save("printer-kept");
    restart(&world, &mut screen, &mut app);
    open(&screen);
    screen.save("printer-after-start");
    let before = stored(&world);
    screen.click(KEEP);
    let file = wait_file(&world, 1, "the 24 hours start", |file| !file.kept);
    let since = file.dangling_since.unwrap();
    assert!(since > file.at, "{before:?} {file:?}");
    screen.click(DELETE);
    sleep(MOMENT);
    screen.save("printer-delete");
    assert!(Path::new(&shown).exists());
    screen.click(YES_DELETE);
    until("the copy is gone", || {
        (!Path::new(&shown).exists() && stored(&world).iter().next().is_none()).then_some(())
    });
    sleep(MOMENT);
    screen.save("printer-empty");
    end(&world, &mut app);
}

/// The back button of the mouse for the X server.
const BACK: &str = "8";

/// The user attaches a file in a ticket. The printer has it until 24 hours after the ticket is gone.
#[test]
fn a_file_of_a_ticket_stays_as_long_as_the_ticket() {
    let (world, mut screen, mut app) = office(&[]);
    let files = world.path("files");
    fs::create_dir(&files).unwrap();
    let original = files.join("shot.png");
    fs::write(&original, png(60, 30)).unwrap();
    tickets::open(&screen);
    drop_files(&screen, tickets::DESCRIPTION, &[&original]);
    sleep(MOMENT);
    screen.key("Tab");
    screen.write("Files");
    sleep(MOMENT);
    screen.click(tickets::RIGHT_BUTTON);
    wait_ticket(&world, 1, "the ticket is there", |_| true);
    fs::remove_file(&original).unwrap();
    screen.key("Escape");
    screen.wait_room();

    // The printer shows the ticket, and the ticket shows the printer.
    open(&screen);
    screen.save("printer-used");
    let file = wait_file(&world, 1, "the file is saved", |_| true);
    assert_eq!((&file.owner, file.dangling_since), (&FileOwner::User, None));
    let printer = screen.area(PANE.0, PANE.1);
    changes(&screen, PANE, || screen.click(PREVIEW));
    screen.save("printer-image");
    changes(&screen, PANE, || screen.key("Escape"));
    assert!(screen.area(PANE.0, PANE.1) == printer, "the same page");
    changes(&screen, PANE, || screen.click(FIRST_USE));
    screen.save("printer-to-ticket");
    changes(&screen, PANE, || screen.click(TICKET_IMAGE));
    screen.save("ticket-to-printer");
    assert!(screen.area(PANE.0, PANE.1) == printer, "the same page");
    changes(&screen, PANE, || screen.click(FIRST_USE));
    // The pointer must not be over the link.
    screen.send(&[screen.moves_to(TICKET_IMAGE)]);
    changes(&screen, PANE, || screen.xdo(&["click", BACK]));
    screen.save("printer-back");
    assert!(
        screen.area(PANE.0, PANE.1) == printer,
        "the same page again"
    );
    changes(&screen, PANE, || screen.click(FIRST_USE));

    // Its 24 hours start with the end of the ticket.
    screen.click(tickets::LEFT_BUTTON);
    sleep(MOMENT);
    screen.click(tickets::RIGHT_BUTTON);
    let file = wait_file(&world, 1, "the 24 hours start", |file| {
        file.dangling_since.is_some()
    });
    let copy = copy_path(&world, &file);
    restart(&world, &mut screen, &mut app);
    open(&screen);
    screen.save("printer-ticket-gone");
    assert!(copy.exists());
    end(&world, &mut app);

    // The time goes on while the office is closed.
    let index = world.state(&world.project()).join(PRINTER_FILE);
    let since = file.dangling_since.unwrap();
    let text = fs::read_to_string(&index).unwrap();
    let old = text.replace(&since.to_string(), &(since - RETENTION_SECONDS).to_string());
    assert_ne!(old, text);
    fs::write(&index, old).unwrap();
    app = start(&world, &screen);
    until("the copy is gone", || {
        (!copy.exists() && stored(&world).iter().next().is_none()).then_some(())
    });
    end(&world, &mut app);
}

/// A drop and a paste, also in a small window.
#[test]
fn the_user_adds_files_in_the_printer() {
    let (world, screen, mut app) = office(&[]);
    let notes = world.path("notes.md");
    fs::write(&notes, "# Notes\n\n- One\n").unwrap();
    open(&screen);
    drop_files(&screen, PREVIEW, &[&notes]);
    let file = wait_file(&world, 1, "the dropped file is there", |_| true);
    assert_eq!((&*file.name, &file.owner), ("notes.md", &FileOwner::User));
    assert_eq!(
        fs::read(copy_path(&world, &file)).unwrap(),
        fs::read(&notes).unwrap()
    );
    sleep(MOMENT);
    screen.save("printer-dropped");
    let picture = clipboard(&screen, &["-target", "image/png"], &png(50, 20));
    sleep(MOMENT);
    screen.key("ctrl+v");
    let file = wait_file(&world, 2, "the pasted image is there", |_| true);
    drop(picture);
    assert_eq!(&*file.name, "image.png");
    assert_eq!(image_size(&copy_path(&world, &file)), (50, 20));
    sleep(MOMENT);
    screen.save("printer-pasted");
    screen.xdo(&["windowsize", "--sync", &screen.window, "640", "360"]);
    sleep(MOMENT);
    screen.save("printer-small");
    end(&world, &mut app);
}
