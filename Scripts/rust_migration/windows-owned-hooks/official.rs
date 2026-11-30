//! This executable is built only for migration QA, inside a new synthetic profile.
use std::{
    env, fs,
    io::{self, Write},
    process, thread,
    time::{Duration, Instant},
};
fn main() {
    let folder = env::current_exe().unwrap().parent().unwrap().to_owned();
    if env::args().skip(1).collect::<Vec<_>>() != ["auth", "status"] {
        process::exit(2)
    }
    if folder.join("pause").exists() {
        fs::write(folder.join("observed"), b"ok").unwrap();
        let start = Instant::now();
        while folder.join("pause").exists() && start.elapsed() < Duration::from_secs(8) {
            thread::sleep(Duration::from_millis(5))
        }
    }
    let bytes = fs::read(folder.join("identity.json")).unwrap_or_default();
    io::stdout().write_all(&bytes).unwrap();
    if bytes.is_empty() {
        process::exit(1)
    }
}
