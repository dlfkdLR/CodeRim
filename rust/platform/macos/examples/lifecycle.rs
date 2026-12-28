//! Run explicitly on an interactive desktop. No access to any user profile.
#[cfg(target_os = "macos")]
fn main() -> Result<(), String> {
    use coderim_presentation::{DesktopAction, DesktopState, Edge};
    use std::sync::mpsc;

    if std::env::args_os()
        .nth(1)
        .is_some_and(|arg| arg == "--self-test")
    {
        return coderim_macos::self_test();
    }
    let (events, actions) = mpsc::channel();
    let (model, updates) = mpsc::channel();
    let worker = std::thread::spawn(move || {
        for edge in [Edge::Left, Edge::Top, Edge::Right, Edge::Bottom] {
            model
                .send(DesktopState {
                    edge,
                    ..DesktopState::sample()
                })
                .unwrap();
        }
        drop(model);
        actions
            .into_iter()
            .filter(|action| action == &DesktopAction::Quit)
            .count()
    });
    coderim_macos::run(DesktopState::sample(), events, updates)?;
    assert_eq!(worker.join().unwrap(), 1);
    println!("PASS AppKit run loop, worker disconnect and single quit");
    Ok(())
}

#[cfg(not(target_os = "macos"))]
fn main() {}
