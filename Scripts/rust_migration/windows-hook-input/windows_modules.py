"""Read the loaded image names of the CLI child used by this Windows installation test."""
import ctypes
from ctypes import wintypes
import time


class ModuleEntry(ctypes.Structure):
    _fields_ = [
        ("size", wintypes.DWORD), ("module_id", wintypes.DWORD),
        ("process_id", wintypes.DWORD), ("global_uses", wintypes.DWORD),
        ("process_uses", wintypes.DWORD), ("base_address", ctypes.c_void_p),
        ("base_size", wintypes.DWORD), ("module", wintypes.HMODULE),
        ("name", wintypes.WCHAR * 256), ("path", wintypes.WCHAR * 260),
    ]


def loaded_modules(child):
    kernel = ctypes.WinDLL("kernel32", use_last_error=True)
    snapshot = kernel.CreateToolhelp32Snapshot
    snapshot.argtypes = [wintypes.DWORD, wintypes.DWORD]
    snapshot.restype = wintypes.HANDLE
    first, following = kernel.Module32FirstW, kernel.Module32NextW
    for read in (first, following):
        read.argtypes = [wintypes.HANDLE, ctypes.POINTER(ModuleEntry)]
        read.restype = wintypes.BOOL
    close = kernel.CloseHandle
    close.argtypes = [wintypes.HANDLE]
    close.restype = wintypes.BOOL

    deadline = time.monotonic() + 3
    while True:
        handle = snapshot(0x08 | 0x10, child.pid)  # TH32CS_SNAPMODULE and TH32CS_SNAPMODULE32
        if handle != wintypes.HANDLE(-1).value:
            break
        error = ctypes.get_last_error()
        if error != 24 or time.monotonic() >= deadline:  # ERROR_BAD_LENGTH during loader changes
            raise ctypes.WinError(error)
        time.sleep(0.01)
    try:
        entry = ModuleEntry()
        entry.size = ctypes.sizeof(entry)
        if not first(handle, ctypes.byref(entry)):
            raise ctypes.WinError(ctypes.get_last_error())
        names = [entry.name.lower()]
        while following(handle, ctypes.byref(entry)):
            names.append(entry.name.lower())
        error = ctypes.get_last_error()
        if error != 18:  # ERROR_NO_MORE_FILES is the only successful end of enumeration.
            raise ctypes.WinError(error)
        return sorted(names)
    finally:
        close(handle)
