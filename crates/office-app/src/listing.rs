//! The files of a folder, for the user who selects one. Another thread reads them, so that no frame waits.

use std::fs;
use std::io::{self, ErrorKind};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, channel};
use std::thread;

/// A visible file or folder.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Entry {
    pub path: PathBuf,
    pub name: String,
    pub is_folder: bool,
}

/// What a path has.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Listing {
    /// The folders come first.
    Folder(Vec<Entry>),
    File(Entry),
    Missing,
    Failed(String),
}

impl Listing {
    pub fn entries(&self) -> &[Entry] {
        match self {
            Self::Folder(entries) => entries,
            Self::File(entry) => std::slice::from_ref(entry),
            Self::Missing | Self::Failed(_) => &[],
        }
    }
}

fn entry(path: PathBuf, is_folder: bool) -> Entry {
    let name = path.file_name().unwrap_or(path.as_os_str());
    Entry {
        name: name.to_string_lossy().into_owned(),
        path,
        is_folder,
    }
}

fn read(path: &Path) -> io::Result<Listing> {
    if !fs::metadata(path)?.is_dir() {
        return Ok(Listing::File(entry(path.to_owned(), false)));
    }
    let mut entries = Vec::new();
    for item in fs::read_dir(path)? {
        let path = item?.path();
        // A broken link is a file that the user cannot attach. The error comes later.
        let is_folder = path.is_dir();
        let entry = entry(path, is_folder);
        if !entry.name.starts_with('.') {
            entries.push(entry);
        }
    }
    entries.sort_by_cached_key(|entry| {
        let name = entry.name.to_lowercase();
        (!entry.is_folder, name, entry.name.clone())
    });
    Ok(Listing::Folder(entries))
}

/// Read a path without a wait. The answer arrives later.
pub fn list(path: &Path) -> Receiver<Listing> {
    let (sender, receiver) = channel();
    let path = path.to_owned();
    thread::spawn(move || {
        let listing = read(&path).unwrap_or_else(|error| match error.kind() {
            ErrorKind::NotFound | ErrorKind::NotADirectory => Listing::Missing,
            _ => Listing::Failed(format!("{}: {error}", path.display())),
        });
        // The user can be in another folder already.
        let _ = sender.send(listing);
    });
    receiver
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn folders_come_first_and_hidden_files_stay_hidden() {
        let folder = tempfile::tempdir().unwrap();
        for name in ["b.txt", "A.png", ".secret"] {
            fs::write(folder.path().join(name), "").unwrap();
        }
        fs::create_dir(folder.path().join("sub")).unwrap();
        let listing = list(folder.path()).recv().unwrap();
        let entries = listing.entries().iter();
        let entries: Vec<_> = entries
            .map(|entry| (entry.name.as_str(), entry.is_folder))
            .collect();
        assert_eq!(entries, [("sub", true), ("A.png", false), ("b.txt", false)]);
        let file = folder.path().join("b.txt");
        let listing = list(&file).recv().unwrap();
        assert_eq!(listing, Listing::File(entry(file, false)));
        let missing = list(&folder.path().join("none")).recv().unwrap();
        assert_eq!(missing, Listing::Missing);
    }
}
