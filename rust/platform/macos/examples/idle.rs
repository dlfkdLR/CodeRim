//! Invoked by rust/compat/baseline/macos/panel.py.
#[cfg(target_os = "macos")]
fn main() -> Result<(), String> {
    coderim_macos::synthetic_panel()
}

#[cfg(not(target_os = "macos"))]
fn main() {}
