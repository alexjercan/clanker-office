//! The files of the tickets: `tickets/<number>/<file>` in the state folder of the floor.
//! These functions wait for the disk, so no caller holds the lock of the floor.

use std::fs::File;
use std::io::{self, Read, Write};
use std::path::Path;

use office_core::ids::TicketId;
use office_core::state::{StateError, StateFolder};
use office_core::ticket::{AttachmentData, NewAttachment, TICKETS_FOLDER, attachment_name};

const COPY_SIZE: usize = 1 << 20;
const NO_FILE: &str = "It is not a file.";
const STOPPED: &str = "The office closes.";

/// Copy the files to the folder of the ticket. The result has the names of the copies.
/// `stops` tells if the floor closes. After an error the caller removes the copies that are ready: `done` has them.
pub(crate) fn copy(
    floor: &Path,
    ticket: TicketId,
    files: &[NewAttachment],
    done: &mut Vec<String>,
    stops: impl Fn() -> bool,
) -> Result<(), String> {
    if files.is_empty() {
        return Ok(());
    }
    let folder = floor.join(TICKETS_FOLDER).join(ticket.to_string());
    let folder = StateFolder::create(folder).map_err(|error| error.to_string())?;
    for file in files {
        copy_one(&folder, file, done, &stops)
            .map_err(|error| format!("Could not attach {}: {error}", file.name))?;
    }
    Ok(())
}

fn copy_one(
    folder: &StateFolder,
    attachment: &NewAttachment,
    done: &mut Vec<String>,
    stops: impl Fn() -> bool,
) -> Result<(), String> {
    let mut input: Box<dyn Read> = match &attachment.data {
        AttachmentData::Bytes(data) => Box::new(data.as_slice()),
        AttachmentData::File(path) => {
            let error = |error: io::Error| format!("{}: {error}", path.display());
            // An open of a pipe can wait forever.
            if !path.metadata().map_err(error)?.is_file() {
                return Err(format!("{}: {NO_FILE}", path.display()));
            }
            Box::new(File::open(path).map_err(error)?)
        }
    };
    let (name, mut output) = create(folder, &attachment.name).map_err(|error| error.to_string())?;
    done.push(name);
    let mut buffer = vec![0; COPY_SIZE];
    loop {
        if stops() {
            return Err(STOPPED.to_owned());
        }
        let size = match input.read(&mut buffer) {
            Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
            size => size.map_err(|error| error.to_string())?,
        };
        if size == 0 {
            break;
        }
        output
            .write_all(&buffer[..size])
            .map_err(|error| error.to_string())?;
    }
    output.sync_all().map_err(|error| error.to_string())
}

/// The attachment has its own name on the disk, or a similar one if an old file is still there.
fn create(folder: &StateFolder, name: &str) -> Result<(String, File), StateError> {
    loop {
        let name = attachment_name(name, |name| folder.file(name).symlink_metadata().is_err());
        // Another change of the same ticket can take the name at this moment.
        if let Some(file) = folder.create_new(&name)? {
            return Ok((name, file));
        }
    }
}

/// Remove files of one ticket. A file that is gone already is no error.
pub(crate) fn remove(floor: &Path, ticket: TicketId, files: &[String]) -> Result<(), StateError> {
    let folder = floor.join(TICKETS_FOLDER).join(ticket.to_string());
    let Some(folder) = StateFolder::open(folder)? else {
        return Ok(());
    };
    files.iter().try_for_each(|name| folder.remove(name))
}

/// Remove the folder of one ticket, and nothing else.
pub(crate) fn remove_all(floor: &Path, ticket: TicketId) -> Result<(), StateError> {
    match StateFolder::open(floor.join(TICKETS_FOLDER))? {
        Some(folder) => folder.remove_folder(&ticket.to_string()),
        None => Ok(()),
    }
}
