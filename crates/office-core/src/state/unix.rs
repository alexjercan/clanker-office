//! Private files on Unix: the mode has no access for other users.

use std::fs::{self, DirBuilder, File, Metadata, OpenOptions};
use std::io;
use std::os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt};
use std::path::{Path, PathBuf};

const SHARED_BITS: u32 = 0o077;

pub fn create_folder(path: &Path) -> io::Result<()> {
    DirBuilder::new().recursive(true).mode(0o700).create(path)
}

/// Create an empty file. False if the name is in use.
pub fn create_file(path: &Path) -> io::Result<bool> {
    match options(OpenOptions::new().write(true).create_new(true)).open(path) {
        Err(error) if error.kind() == io::ErrorKind::AlreadyExists => Ok(false),
        file => file.map(|_| true),
    }
}

/// A new file is private. A link is an error.
pub fn options(options: &mut OpenOptions) -> &mut OpenOptions {
    options
        .mode(0o600)
        .custom_flags(rustix::fs::OFlags::NOFOLLOW.bits().cast_signed())
}

fn is_own(meta: &Metadata) -> bool {
    meta.uid() == rustix::process::geteuid().as_raw() && meta.mode() & SHARED_BITS == 0
}

/// A link is not a private folder.
pub fn is_private_folder(path: &Path) -> io::Result<bool> {
    let meta = fs::symlink_metadata(path)?;
    Ok(meta.is_dir() && is_own(&meta))
}

pub fn is_private_file(file: &File) -> io::Result<bool> {
    let meta = file.metadata()?;
    Ok(meta.is_file() && meta.nlink() == 1 && is_own(&meta))
}

/// The access of the folder is enough to remove a read-only file.
pub fn permit_removal(_: &Path) -> io::Result<()> {
    Ok(())
}

/// Make a rename permanent.
pub fn sync_folder(path: &Path) -> io::Result<()> {
    File::open(path)?.sync_all()
}

pub fn usual_path(path: PathBuf) -> PathBuf {
    path
}
