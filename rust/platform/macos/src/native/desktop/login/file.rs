//! Descriptor-relative operations on one explicitly approved Codex home.
//! Keep all Darwin FFI here. No login contents leave the login module.
use super::{Error, Result};
use std::{
    ffi::{CString, c_void},
    fs::{File, OpenOptions},
    io::{Read, Write},
    os::{
        fd::{AsRawFd, FromRawFd},
        unix::{
            ffi::OsStrExt,
            fs::{MetadataExt, OpenOptionsExt},
        },
    },
    path::{Path, PathBuf},
};
use zeroize::Zeroizing;

const LIMIT: u64 = 262_144;
const AUTH: &std::ffi::CStr = c"auth.json";

unsafe extern "C" {
    fn acl_get_fd_np(fd: i32, kind: i32) -> *mut c_void;
    fn acl_valid(acl: *mut c_void) -> i32;
    fn acl_get_entry(acl: *mut c_void, pos: i32, entry: *mut *mut c_void) -> i32;
    fn acl_get_tag_type(entry: *mut c_void, tag: *mut i32) -> i32;
    fn acl_get_qualifier(entry: *mut c_void) -> *mut c_void;
    fn acl_free(data: *mut c_void) -> i32;
    fn mbr_uid_to_uuid(uid: u32, id: *mut u8) -> i32;
    fn proc_listpidspath(
        kind: u32,
        uid: u32,
        path: *const libc::c_char,
        flags: u32,
        buffer: *mut c_void,
        bytes: i32,
    ) -> i32;
}

fn uid() -> u32 {
    // SAFETY: no arguments or preconditions.
    unsafe { libc::geteuid() }
}

struct Acl(*mut c_void);
impl Drop for Acl {
    fn drop(&mut self) {
        // SAFETY: each owned Darwin ACL or qualifier is released exactly once.
        unsafe {
            acl_free(self.0);
        }
    }
}

fn private_acl(file: &File) -> bool {
    // SAFETY: The descriptor stays open. Entries are borrowed only within the
    // ACL lifetime. Darwin extended ACL qualifiers are 16-byte UUIDs.
    unsafe {
        let p = acl_get_fd_np(file.as_raw_fd(), 0x100); // ACL_TYPE_EXTENDED
        if p.is_null() {
            return std::io::Error::last_os_error().raw_os_error() == Some(libc::ENOENT);
        }
        let acl = Acl(p);
        if acl_valid(acl.0) != 0 {
            return false;
        }
        let mut pos = 0; // ACL_FIRST_ENTRY
        loop {
            let mut entry = std::ptr::null_mut();
            if acl_get_entry(acl.0, pos, &mut entry) != 0 {
                return std::io::Error::last_os_error().raw_os_error() == Some(libc::EINVAL);
            }
            pos = -1; // ACL_NEXT_ENTRY
            let mut tag = 0;
            if entry.is_null() || acl_get_tag_type(entry, &mut tag) != 0 {
                return false;
            }
            if tag == 2 {
                continue;
            } // ACL_EXTENDED_DENY
            if tag != 1 {
                return false;
            }
            let p = acl_get_qualifier(entry);
            if p.is_null() {
                return false;
            }
            let qualifier = Acl(p);
            let mut owner = [0u8; 16];
            if mbr_uid_to_uuid(uid(), owner.as_mut_ptr()) != 0
                || std::slice::from_raw_parts(qualifier.0.cast::<u8>(), 16) != owner
            {
                return false;
            }
        }
    }
}

pub(super) struct Home {
    dir: File,
    path: PathBuf,
}

impl Home {
    pub(super) fn open(path: &Path) -> Result<Self> {
        // System temporary folders can have a /var -> /private/var prefix.
        // Resolve only the parent. Never follow a redirected account folder.
        if !path.is_absolute() {
            return Err(Error::Unsafe);
        }
        let path = path
            .parent()
            .ok_or(Error::Unsafe)?
            .canonicalize()
            .map_err(|_| Error::Unsafe)?
            .join(path.file_name().ok_or(Error::Unsafe)?);
        let dir = OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_DIRECTORY | libc::O_NOFOLLOW_ANY | libc::O_CLOEXEC)
            .open(&path)
            .map_err(|_| Error::Unsafe)?;
        let info = dir.metadata().map_err(|_| Error::Unsafe)?;
        if !info.is_dir() || info.uid() != uid() || info.mode() & 0o022 != 0 || !private_acl(&dir) {
            return Err(Error::Unsafe);
        }
        Ok(Self { dir, path })
    }

    pub(super) fn lock(&self) -> Result<()> {
        self.dir.try_lock().map_err(|_| Error::Busy)
    }

    fn still_here(&self) -> Result<()> {
        let info = self.dir.metadata().map_err(|_| Error::Unsafe)?;
        let current = std::fs::symlink_metadata(&self.path).map_err(|_| Error::Changed)?;
        if (info.dev(), info.ino()) != (current.dev(), current.ino()) {
            return Err(Error::Changed);
        }
        if info.uid() != uid() || info.mode() & 0o022 != 0 || !private_acl(&self.dir) {
            return Err(Error::Unsafe);
        }
        Ok(())
    }

    pub(super) fn read(&self) -> Result<Option<Zeroizing<Vec<u8>>>> {
        self.still_here()?;
        // SAFETY: fixed, single-component name and a live directory descriptor.
        let fd = unsafe {
            libc::openat(
                self.dir.as_raw_fd(),
                AUTH.as_ptr(),
                libc::O_RDONLY | libc::O_NOFOLLOW | libc::O_CLOEXEC | libc::O_NONBLOCK,
            )
        };
        if fd < 0 {
            return if std::io::Error::last_os_error().kind() == std::io::ErrorKind::NotFound {
                Ok(None)
            } else {
                Err(Error::Unsafe)
            };
        }
        // SAFETY: openat returned a new owned descriptor.
        let file = unsafe { File::from_raw_fd(fd) };
        check_file(&file)?;
        let mut data = Zeroizing::new(Vec::with_capacity(LIMIT as usize + 1));
        file.take(LIMIT + 1)
            .read_to_end(&mut data)
            .map_err(|_| Error::Unsafe)?;
        if data.is_empty() || data.len() > LIMIT as usize {
            return Err(Error::Invalid);
        }
        Ok(Some(data))
    }

    pub(super) fn held(&self) -> Result<bool> {
        self.still_here()?;
        let path = CString::new(self.path.join("auth.json").as_os_str().as_bytes())
            .map_err(|_| Error::Unsafe)?;
        // SAFETY: PROC_UID_ONLY restricts the query to this user. We only
        // need a yes/no answer for this one pathname, never process arguments.
        let mut pids = [0i32; 8];
        let n = unsafe {
            proc_listpidspath(
                4,
                uid(),
                path.as_ptr(),
                2,
                pids.as_mut_ptr().cast(),
                size_of_val(&pids) as i32,
            )
        };
        if n < 0 {
            return Err(Error::Unsafe);
        }
        Ok(n > 0)
    }

    pub(super) fn replace(
        &self,
        expected: Option<&[u8]>,
        bytes: &[u8],
        approve: impl FnOnce() -> bool,
    ) -> Result<()> {
        if bytes.is_empty() || bytes.len() > LIMIT as usize {
            return Err(Error::Invalid);
        }
        self.still_here()?;
        let dir = self.dir.as_raw_fd();
        // SAFETY: arc4random needs no storage from the caller.
        let nonce = unsafe { libc::arc4random() };
        let name = CString::new(format!(".coderim-{}-{nonce:x}", std::process::id())).unwrap();
        // SAFETY: the kernel creates a fresh owner-only inode or fails.
        let fd = unsafe {
            libc::openat(
                dir,
                name.as_ptr(),
                libc::O_WRONLY | libc::O_CLOEXEC | libc::O_CREAT | libc::O_EXCL | libc::O_NOFOLLOW,
                0o600 as libc::c_int,
            )
        };
        if fd < 0 {
            return Err(Error::Unsafe);
        }
        // SAFETY: this fd is newly created and owned only by staged.
        let mut staged = unsafe { File::from_raw_fd(fd) };
        let publish = || -> Result<()> {
            check_file(&staged)?;
            staged
                .write_all(bytes)
                .and_then(|()| staged.sync_all())
                .map_err(|_| Error::Unsafe)?;
            if !approve() {
                return Err(Error::Changed);
            }
            if self.read()?.as_deref().map(Vec::as_slice) != expected {
                return Err(Error::Changed);
            }
            if expected.is_some() && self.held()? {
                return Err(Error::Busy);
            }
            let written = staged.metadata().map_err(|_| Error::Unsafe)?;
            let linked = std::fs::symlink_metadata(self.path.join(name.to_str().unwrap()))
                .map_err(|_| Error::Changed)?;
            if (written.dev(), written.ino()) != (linked.dev(), linked.ino()) {
                return Err(Error::Changed);
            }
            check_file(&staged)?;
            let flags = if expected.is_none() {
                libc::RENAME_EXCL
            } else {
                0
            };
            // SAFETY: both names refer to this same open directory. An
            // initially absent login must never overwrite another sign-in.
            if unsafe { libc::renameatx_np(dir, name.as_ptr(), dir, AUTH.as_ptr(), flags) } != 0 {
                return Err(Error::Changed);
            }
            // A successful rename is the commit point.
            let _ = self.dir.sync_all();
            Ok(())
        };
        let result = publish();
        if result.is_err() {
            // SAFETY: remove only our exclusive staging filename.
            unsafe {
                libc::unlinkat(dir, name.as_ptr(), 0);
            }
        }
        result
    }
}

fn check_file(file: &File) -> Result<()> {
    let info = file.metadata().map_err(|_| Error::Unsafe)?;
    if !info.is_file()
        || info.uid() != uid()
        || info.nlink() != 1
        || info.mode() & 0o077 != 0
        || info.len() > LIMIT
        || !private_acl(file)
    {
        return Err(Error::Unsafe);
    }
    Ok(())
}
