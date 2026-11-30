//! Install and repair only CodeRim's managed CLI names. Foundation supplies
//! URL and Cocoa error semantics, including native Unicode link comparison.
use std::ffi::{CStr, CString, c_char, c_void};
use std::io;

type Host = unsafe extern "C" fn(*mut c_void, u32, *const c_char) -> i32;
const DIRECTORY: u32 = 0;
const NATIVE_TARGET: u32 = 1;
const EXISTS: u32 = 2;
const CREATE: u32 = 3;
const NONE: i32 = 0;
const CURRENT: i32 = 1;
const MANAGED: i32 = 2;
const FOREIGN: i32 = 3;
const OTHER_COMMAND: i32 = -1;
const FOUNDATION_ERROR: i32 = -2;
const HELPER: &[u8] = b"/Contents/Helpers/CodeRimCLI";
const OLD_HELPER: &[u8] = b"/Contents/Helpers/CodexMeterCLI";

unsafe extern "C" {
    fn uuid_generate_random(out: *mut u8);
    fn uuid_unparse_upper(uuid: *const u8, out: *mut c_char);
}

struct Installer<'a> {
    directory: &'a CStr,
    helper: &'a CStr,
    host: Host,
    context: *mut c_void,
}

impl Installer<'_> {
    fn native(&self, action: u32, name: &CStr) -> i32 {
        // SAFETY: the Swift context and callback live through the whole run.
        unsafe { (self.host)(self.context, action, name.as_ptr()) }
    }

    fn path(&self, name: &CStr) -> CString {
        let base = self.directory.to_bytes();
        let mut path = Vec::with_capacity(base.len() + name.to_bytes().len() + 1);
        path.extend_from_slice(base);
        if !base.ends_with(b"/") {
            path.push(b'/');
        }
        path.extend_from_slice(name.to_bytes());
        CString::new(path).expect("two C strings and a separator cannot contain NUL")
    }

    fn target(&self, name: &CStr) -> i32 {
        if !self.directory.to_bytes().is_ascii() {
            return self.native(NATIVE_TARGET, name);
        }
        let path = self.path(name);
        let mut buf = [0u8; libc::PATH_MAX as usize];
        let count = unsafe { libc::readlink(path.as_ptr(), buf.as_mut_ptr().cast(), buf.len()) };
        if count < 0 {
            return NONE;
        }
        let target = &buf[..count as usize];
        let helper = self.helper.to_bytes();
        if target == helper {
            return CURRENT;
        }
        // Swift String equality handles canonically equivalent scalars, even
        // where one side is ASCII (for example the Kelvin sign). FileManager
        // also owns the original treatment of undecodable link destinations.
        if target.len() == buf.len() || !target.is_ascii() || !helper.is_ascii() {
            return self.native(NATIVE_TARGET, name);
        }
        let Some(app) = helper.strip_suffix(HELPER) else {
            return self.native(NATIVE_TARGET, name);
        };
        if target.strip_suffix(OLD_HELPER) == Some(app) {
            return MANAGED;
        }
        let old_app = target
            .strip_suffix(HELPER)
            .or_else(|| target.strip_suffix(OLD_HELPER));
        let parent = app
            .iter()
            .rposition(|byte| *byte == b'/')
            .map_or(&[][..], |cut| &app[..cut]);
        if old_app.and_then(|p| p.strip_suffix(b"/CodexMeter.app")) == Some(parent) {
            MANAGED
        } else {
            FOREIGN
        }
    }

    fn replace(&self, name: &CStr) -> Result<(), i32> {
        let mut id = [0u8; 16];
        let mut temporary = *b".coderim-cli-00000000-0000-0000-0000-000000000000\0";
        unsafe {
            uuid_generate_random(id.as_mut_ptr());
            uuid_unparse_upper(
                id.as_ptr(),
                temporary.as_mut_ptr().add(b".coderim-cli-".len()).cast(),
            );
        }
        let temporary = CStr::from_bytes_with_nul(&temporary)
            .expect("uuid_unparse_upper terminates its result");
        if self.native(CREATE, temporary) != 0 {
            return Err(FOUNDATION_ERROR);
        }
        let source = self.path(temporary);
        let destination = self.path(name);
        if unsafe { libc::rename(source.as_ptr(), destination.as_ptr()) } != 0 {
            let errno = io::Error::last_os_error()
                .raw_os_error()
                .unwrap_or(libc::EIO);
            unsafe { libc::unlink(source.as_ptr()) };
            return Err(-256 - errno);
        }
        Ok(())
    }

    fn install_link(&self, name: &CStr) -> Result<(), i32> {
        match self.target(name) {
            CURRENT => Ok(()),
            MANAGED => self.replace(name),
            NONE if self.native(EXISTS, name) == 0 => {
                if self.native(CREATE, name) == 0 {
                    Ok(())
                } else {
                    Err(FOUNDATION_ERROR)
                }
            }
            _ => Err(OTHER_COMMAND),
        }
    }

    fn run(&self, install: bool) -> Result<i32, i32> {
        if install {
            if self.native(DIRECTORY, c"") != 0 {
                return Err(FOUNDATION_ERROR);
            }
            self.install_link(c"coderim")?;
            if matches!(self.target(c"codexmeter"), CURRENT | MANAGED) {
                self.install_link(c"codexmeter")?;
            }
            return Ok(0);
        }
        let mut repaired = 0;
        for name in [c"coderim", c"codexmeter"] {
            if self.target(name) == MANAGED {
                self.replace(name)?;
                repaired += 1;
            }
        }
        Ok(repaired)
    }
}

/// # Safety
/// Both paths are readable, terminated local paths. The caller owns the
/// callback context for this synchronous invocation and every callback name
/// is borrowed only until the callback returns.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn cr_install_cli_links(
    directory: *const c_char,
    helper: *const c_char,
    install: u8,
    context: *mut c_void,
    host: Option<Host>,
) -> i32 {
    let Some(host) = host else {
        return FOUNDATION_ERROR;
    };
    if directory.is_null() || helper.is_null() || context.is_null() || install > 1 {
        return FOUNDATION_ERROR;
    }
    let installer = Installer {
        directory: unsafe { CStr::from_ptr(directory) },
        helper: unsafe { CStr::from_ptr(helper) },
        context,
        host,
    };
    installer.run(install != 0).unwrap_or_else(|error| error)
}
