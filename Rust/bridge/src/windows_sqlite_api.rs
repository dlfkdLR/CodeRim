//! Calls the SQLite library already in use by the Windows .NET history provider.
//! The static version and source-ID addresses come directly from SQLitePCL. Both
//! must match the selected module before any connection is passed to its functions.

use std::ffi::{CStr, c_int, c_void};
use std::ptr;

#[cfg(target_os = "windows")]
mod library {
    use super::*;
    use std::ffi::c_char;
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetModuleHandleExW(flags: u32, address: *const u16, handle: *mut *mut c_void) -> i32;
        fn GetProcAddress(handle: *mut c_void, name: *const c_char) -> *mut c_void;
        fn FreeLibrary(handle: *mut c_void) -> i32;
    }
    pub(super) fn acquire(address: *const u8) -> *mut c_void {
        let mut handle = ptr::null_mut();
        // FROM_ADDRESS selects an existing image and increments its reference count.
        if unsafe { GetModuleHandleExW(4, address.cast(), &mut handle) } == 0 {
            return ptr::null_mut();
        }
        handle
    }
    pub(super) fn symbol(handle: *mut c_void, name: &CStr) -> *mut c_void {
        unsafe { GetProcAddress(handle, name.as_ptr()) }
    }
    pub(super) fn release(handle: *mut c_void) {
        unsafe { FreeLibrary(handle) };
    }
}

#[cfg(target_os = "macos")]
mod library {
    use super::*;
    pub(super) fn acquire(address: *const u8) -> *mut c_void {
        let mut info = std::mem::MaybeUninit::<libc::Dl_info>::uninit();
        if unsafe { libc::dladdr(address.cast(), info.as_mut_ptr()) } == 0 {
            return ptr::null_mut();
        }
        let name = unsafe { info.assume_init() }.dli_fname;
        if name.is_null() {
            return ptr::null_mut();
        }
        // NOLOAD retains the image identified by dladdr and cannot load another SQLite.
        unsafe { libc::dlopen(name, libc::RTLD_NOLOAD | libc::RTLD_LAZY) }
    }
    pub(super) fn symbol(handle: *mut c_void, name: &CStr) -> *mut c_void {
        unsafe { libc::dlsym(handle, name.as_ptr()) }
    }
    pub(super) fn release(handle: *mut c_void) {
        unsafe { libc::dlclose(handle) };
    }
}

struct Module(*mut c_void);
impl Drop for Module {
    fn drop(&mut self) {
        library::release(self.0);
    }
}

pub(super) type Statement = *mut c_void;
type Identifier = unsafe extern "C" fn() -> *const u8;
type BindText = unsafe extern "C" fn(Statement, c_int, *const u8, c_int, isize) -> c_int;
type BindNull = unsafe extern "C" fn(Statement, c_int) -> c_int;
type BindInteger = unsafe extern "C" fn(Statement, c_int, i64) -> c_int;
type Unary = unsafe extern "C" fn(Statement) -> c_int;
type ColumnType = unsafe extern "C" fn(Statement, c_int) -> c_int;
type ColumnInteger = unsafe extern "C" fn(Statement, c_int) -> i64;

pub(super) struct Api {
    _module: Module,
    pub(super) text: BindText,
    pub(super) null: BindNull,
    pub(super) integer: BindInteger,
    pub(super) step: Unary,
    pub(super) reset: Unary,
    pub(super) clear: Unary,
    pub(super) column_type: ColumnType,
    pub(super) column_integer: ColumnInteger,
    pub(super) column_text: unsafe extern "C" fn(Statement, c_int) -> *const u8,
    pub(super) column_bytes: unsafe extern "C" fn(Statement, c_int) -> c_int,
}

impl Api {
    pub(super) fn acquire(version: *const u8, source: *const u8) -> Option<Self> {
        if version.is_null() || source.is_null() {
            return None;
        }
        let handle = library::acquire(version);
        if handle.is_null() {
            return None;
        }
        let module = Module(handle);
        macro_rules! function {
            ($name:expr, $ty:ty) => {{
                let pointer = library::symbol(handle, $name);
                if pointer.is_null() {
                    return None;
                }
                // These SQLite C exports have the named, stable signatures. The module
                // reference is held until every statement using this API has returned.
                unsafe { std::mem::transmute::<*mut c_void, $ty>(pointer) }
            }};
        }
        let get_version = function!(c"sqlite3_libversion", Identifier);
        let get_source = function!(c"sqlite3_sourceid", Identifier);
        if unsafe { get_version() } != version || unsafe { get_source() } != source {
            return None;
        }
        Some(Self {
            _module: module,
            text: function!(c"sqlite3_bind_text", BindText),
            null: function!(c"sqlite3_bind_null", BindNull),
            integer: function!(c"sqlite3_bind_int64", BindInteger),
            step: function!(c"sqlite3_step", Unary),
            reset: function!(c"sqlite3_reset", Unary),
            clear: function!(c"sqlite3_clear_bindings", Unary),
            column_type: function!(c"sqlite3_column_type", ColumnType),
            column_integer: function!(c"sqlite3_column_int64", ColumnInteger),
            column_text: function!(
                c"sqlite3_column_text",
                unsafe extern "C" fn(Statement, c_int) -> *const u8
            ),
            column_bytes: function!(
                c"sqlite3_column_bytes",
                unsafe extern "C" fn(Statement, c_int) -> c_int
            ),
        })
    }
}
