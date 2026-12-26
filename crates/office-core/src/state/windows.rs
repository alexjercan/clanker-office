//! Private files on Windows: the access list names only the user.

use std::ffi::c_void;
use std::fs::{File, OpenOptions};
use std::io;
use std::os::windows::ffi::OsStrExt;
use std::os::windows::fs::OpenOptionsExt;
use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
use std::path::{Component, Path, PathBuf, Prefix};
use std::ptr::null_mut;

use windows_sys::Win32::Foundation::{HANDLE, INVALID_HANDLE_VALUE, LocalFree, TRUE};
use windows_sys::Win32::Security::Authorization::{
    ConvertSidToStringSidW, ConvertStringSecurityDescriptorToSecurityDescriptorW, GetSecurityInfo,
    SDDL_REVISION_1, SE_FILE_OBJECT,
};
use windows_sys::Win32::Security::{
    ACCESS_ALLOWED_ACE, ACE_HEADER, ACL, DACL_SECURITY_INFORMATION, EqualSid, GetAce,
    GetTokenInformation, IsWellKnownSid, OWNER_SECURITY_INFORMATION, PSECURITY_DESCRIPTOR, PSID,
    SECURITY_ATTRIBUTES, TOKEN_OWNER, TOKEN_QUERY, TOKEN_USER, TokenOwner, TokenUser,
    WinLocalSystemSid,
};
use windows_sys::Win32::Storage::FileSystem::{
    BY_HANDLE_FILE_INFORMATION, CREATE_NEW, CreateDirectoryW, CreateFileW,
    FILE_ATTRIBUTE_DIRECTORY, FILE_ATTRIBUTE_NORMAL, FILE_ATTRIBUTE_REPARSE_POINT,
    FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OPEN_REPARSE_POINT, FILE_GENERIC_WRITE,
    FILE_READ_ATTRIBUTES, FILE_SHARE_DELETE, FILE_SHARE_READ, FILE_SHARE_WRITE,
    GetFileInformationByHandle, READ_CONTROL,
};
use windows_sys::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};

/// The type of an entry that permits something.
const ACCESS_ALLOWED: u8 = 0;

fn check(result: i32) -> io::Result<()> {
    if result == 0 {
        Err(io::Error::last_os_error())
    } else {
        Ok(())
    }
}

fn wide(text: &std::ffi::OsStr) -> Vec<u16> {
    text.encode_wide().chain([0]).collect()
}

/// Memory that a Windows function gave.
struct Local(*mut c_void);

impl Drop for Local {
    fn drop(&mut self) {
        // SAFETY: a Windows function gave this memory, and nothing uses it after this value.
        unsafe { LocalFree(self.0) };
    }
}

/// Facts about the user of this process. The memory has the alignment that the structures need.
struct Identity {
    user: Vec<u64>,
    owner: Vec<u64>,
}

impl Identity {
    fn read() -> io::Result<Self> {
        let mut token: HANDLE = null_mut();
        // SAFETY: the pointer is valid during the call.
        check(unsafe { OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &raw mut token) })?;
        // SAFETY: the call above gave this handle to us.
        let token = unsafe { OwnedHandle::from_raw_handle(token) };
        let read = |kind| {
            let mut size = 0;
            // SAFETY: a call without memory only gives the size.
            unsafe {
                GetTokenInformation(token.as_raw_handle(), kind, null_mut(), 0, &raw mut size)
            };
            let mut data = vec![0_u64; (size as usize).div_ceil(size_of::<u64>())];
            let room = data.as_mut_ptr().cast();
            // SAFETY: the memory has at least `size` bytes.
            check(unsafe {
                GetTokenInformation(token.as_raw_handle(), kind, room, size, &raw mut size)
            })?;
            Ok::<_, io::Error>(data)
        };
        Ok(Self {
            user: read(TokenUser)?,
            owner: read(TokenOwner)?,
        })
    }

    fn user(&self) -> PSID {
        // SAFETY: Windows wrote this structure into the memory.
        unsafe { (*self.user.as_ptr().cast::<TOKEN_USER>()).User.Sid }
    }

    /// New files belong to it. For an administrator it can be the group.
    fn owner(&self) -> PSID {
        // SAFETY: Windows wrote this structure into the memory.
        unsafe { (*self.owner.as_ptr().cast::<TOKEN_OWNER>()).Owner }
    }
}

/// Only the user has access, also to new files in the folder.
fn private_access() -> io::Result<Local> {
    let identity = Identity::read()?;
    let mut name = null_mut();
    // SAFETY: the user stays valid during the call.
    check(unsafe { ConvertSidToStringSidW(identity.user(), &raw mut name) })?;
    let name = Local(name.cast());
    let start: *const u16 = name.0.cast();
    // SAFETY: the text has a zero at its end.
    let sid = unsafe {
        let length = (0..).take_while(|index| *start.add(*index) != 0).count();
        String::from_utf16_lossy(std::slice::from_raw_parts(start, length))
    };
    let text = wide(format!("O:{sid}D:P(A;OICI;FA;;;{sid})").as_ref());
    let mut access: PSECURITY_DESCRIPTOR = null_mut();
    // SAFETY: the text has a zero at its end, and the pointer is valid.
    check(unsafe {
        ConvertStringSecurityDescriptorToSecurityDescriptorW(
            text.as_ptr(),
            SDDL_REVISION_1,
            &raw mut access,
            null_mut(),
        )
    })?;
    Ok(Local(access))
}

fn attributes(access: &Local) -> SECURITY_ATTRIBUTES {
    SECURITY_ATTRIBUTES {
        nLength: size_of::<SECURITY_ATTRIBUTES>() as u32,
        lpSecurityDescriptor: access.0,
        bInheritHandle: 0,
    }
}

/// Create an empty private file. False if the name is in use. The standard library cannot give an access list.
pub fn create_file(path: &Path) -> io::Result<bool> {
    if path.symlink_metadata().is_ok() {
        return Ok(false);
    }
    let access = private_access()?;
    let attributes = attributes(&access);
    // SAFETY: the path has a zero at its end, and the access list is valid during the call.
    let file = unsafe {
        CreateFileW(
            wide(path.as_os_str()).as_ptr(),
            FILE_GENERIC_WRITE,
            FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
            &raw const attributes,
            CREATE_NEW,
            FILE_ATTRIBUTE_NORMAL,
            null_mut(),
        )
    };
    if file == INVALID_HANDLE_VALUE {
        let error = io::Error::last_os_error();
        // Another thread or process can be faster.
        return if error.kind() == io::ErrorKind::AlreadyExists {
            Ok(false)
        } else {
            Err(error)
        };
    }
    // SAFETY: the call above gave this handle to us.
    drop(unsafe { OwnedHandle::from_raw_handle(file) });
    Ok(true)
}

/// Create a folder and its missing parents.
pub fn create_folder(path: &Path) -> io::Result<()> {
    if path.is_dir() {
        return Ok(());
    }
    if let Some(parent) = path.parent() {
        create_folder(parent)?;
    }
    let access = private_access()?;
    let attributes = attributes(&access);
    // SAFETY: the path has a zero at its end, and the access list is valid during the call.
    match check(unsafe { CreateDirectoryW(wide(path.as_os_str()).as_ptr(), &raw const attributes) })
    {
        // Another process can be faster.
        Err(error) if error.kind() == io::ErrorKind::AlreadyExists => Ok(()),
        result => result,
    }
}

/// A link opens as itself, and the check refuses it.
pub fn options(options: &mut OpenOptions) -> &mut OpenOptions {
    options.custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
}

/// Only the user and the system have access.
fn is_own(file: &File) -> io::Result<bool> {
    let identity = Identity::read()?;
    let mut owner: PSID = null_mut();
    let mut list: *mut ACL = null_mut();
    let mut access: PSECURITY_DESCRIPTOR = null_mut();
    // SAFETY: the pointers are valid during the call.
    let error = unsafe {
        GetSecurityInfo(
            file.as_raw_handle(),
            SE_FILE_OBJECT,
            OWNER_SECURITY_INFORMATION | DACL_SECURITY_INFORMATION,
            &raw mut owner,
            null_mut(),
            &raw mut list,
            null_mut(),
            &raw mut access,
        )
    };
    if error != 0 {
        return Err(io::Error::from_raw_os_error(error.cast_signed()));
    }
    let _access = Local(access);
    // SAFETY: the owner and the list are parts of `access`, which is still valid.
    unsafe {
        let is_user = |sid| EqualSid(sid, identity.user()) == TRUE;
        if owner.is_null() || !(is_user(owner) || EqualSid(owner, identity.owner()) == TRUE) {
            return Ok(false);
        }
        // Without a list everybody has access.
        if list.is_null() {
            return Ok(false);
        }
        for index in 0..u32::from((*list).AceCount) {
            let mut entry = null_mut();
            check(GetAce(list, index, &raw mut entry))?;
            if (*entry.cast::<ACE_HEADER>()).AceType != ACCESS_ALLOWED {
                return Ok(false);
            }
            let sid = (&raw mut (*entry.cast::<ACCESS_ALLOWED_ACE>()).SidStart).cast();
            if !is_user(sid) && IsWellKnownSid(sid, WinLocalSystemSid) != TRUE {
                return Ok(false);
            }
        }
    }
    Ok(true)
}

fn information(file: &File) -> io::Result<BY_HANDLE_FILE_INFORMATION> {
    // SAFETY: zero is a valid value for each field.
    let mut data: BY_HANDLE_FILE_INFORMATION = unsafe { std::mem::zeroed() };
    // SAFETY: the pointer is valid during the call.
    check(unsafe { GetFileInformationByHandle(file.as_raw_handle(), &raw mut data) })?;
    Ok(data)
}

fn is_kind(file: &BY_HANDLE_FILE_INFORMATION, is_folder: bool) -> bool {
    let has = |attribute| file.dwFileAttributes & attribute != 0;
    has(FILE_ATTRIBUTE_DIRECTORY) == is_folder && !has(FILE_ATTRIBUTE_REPARSE_POINT)
}

/// A link is not a private folder.
pub fn is_private_folder(path: &Path) -> io::Result<bool> {
    let folder = OpenOptions::new()
        .access_mode(FILE_READ_ATTRIBUTES | READ_CONTROL)
        .custom_flags(FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT)
        .open(path)?;
    Ok(is_kind(&information(&folder)?, true) && is_own(&folder)?)
}

pub fn is_private_file(file: &File) -> io::Result<bool> {
    let data = information(file)?;
    Ok(is_kind(&data, false) && data.nNumberOfLinks == 1 && is_own(file)?)
}

/// Windows does not remove a read-only file.
pub fn permit_removal(path: &Path) -> io::Result<()> {
    let mut access = path.symlink_metadata()?.permissions();
    if access.readonly() {
        #[expect(
            clippy::permissions_set_readonly_false,
            reason = "the access list of the file stays the same"
        )]
        access.set_readonly(false);
        std::fs::set_permissions(path, access)?;
    }
    Ok(())
}

/// Windows has no such call for a folder. Its file system writes a rename to a journal.
pub fn sync_folder(_: &Path) -> io::Result<()> {
    Ok(())
}

/// `C:\\folder` in place of `\\\\?\\C:\\folder`, because many programs do not know the second form.
pub fn usual_path(path: PathBuf) -> PathBuf {
    let mut parts = path.components();
    let start = match parts.next() {
        Some(Component::Prefix(prefix)) => match prefix.kind() {
            Prefix::VerbatimDisk(disk) => format!("{}:", char::from(disk)).into(),
            Prefix::VerbatimUNC(server, share) => {
                let mut start = std::ffi::OsString::from("\\\\");
                start.push(server);
                start.push("\\");
                start.push(share);
                start
            }
            _ => return path,
        },
        _ => return path,
    };
    let mut result = PathBuf::from(start);
    result.extend(parts);
    result
}
